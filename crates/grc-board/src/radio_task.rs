//! The radio task: sends uplink frames, delivers received packets and retunes
//! on command. The policy is `grc_stick::radio::Machine`; this file awaits the
//! real events and carries out the action it returns.

use crate::bus::{Bus, Packet, RadioCommand, now_ms};
use core::sync::atomic::Ordering;
use embassy_futures::select::{Either4, select4};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use grc_fprime::{ContinuousWaveRejectReason, ContinuousWaveState, Event, LoRaMode, Telemetry};
use grc_radio::Radio;
use grc_stick::config::{
    BOOT_SPREADING_FACTOR, EVENT_THROTTLE, MAX_CW_DURATION_S, MAX_LORA_PAYLOAD,
    RADIO_INIT_ATTEMPTS, RADIO_INIT_RETRY_MS,
};
use grc_stick::control::Report;
use grc_stick::link::{build_packet, strip_header};
use grc_stick::pool::Handle;
use grc_stick::radio::{Action, Input, Machine, State};
use grc_stick::throttle::Throttle;

/// Longest a send may take: more than the air time of the largest frame at
/// SF9, so only a chip that never signals TX done trips it.
const TX_TIMEOUT: Duration = Duration::from_secs(4);

/// Logs a failed driver call and says whether it worked, so no error is
/// dropped without a trace. The task's reaction (a retry, a state change)
/// stays with the caller.
fn worked<T, E: core::fmt::Debug>(what: &str, result: Result<T, E>) -> bool {
    match result {
        Ok(_) => true,
        Err(error) => {
            defmt::warn!("radio {}: {}", what, defmt::Debug2Format(&error));
            false
        }
    }
}

/// The radio's counters and the throttles on its events.
struct Stats {
    /// The carrier the operator was last told is set: the boot one, then each
    /// `SET_FREQ` that was reported as done.
    confirmed_hz: u32,
    /// The chip may be on another carrier than `confirmed_hz` (a retune that
    /// was undone, or failed part way).
    carrier_dirty: bool,
    /// The spreading factor the operator was last told is set: the boot one,
    /// then each `SET_SPREADING_FACTOR` that was reported as done.
    confirmed_sf: u8,
    /// The chip may use another spreading factor than `confirmed_sf`.
    sf_dirty: bool,
    bytes_sent: u64,
    bytes_received: u64,
    send_failures: u32,
    send_failed: Throttle,
    config_failed: Throttle,
    allocation_failed: Throttle,
}

impl Stats {
    const fn new(boot_hz: u32) -> Self {
        Self {
            confirmed_hz: boot_hz,
            carrier_dirty: false,
            confirmed_sf: BOOT_SPREADING_FACTOR,
            sf_dirty: false,
            bytes_sent: 0,
            bytes_received: 0,
            send_failures: 0,
            send_failed: Throttle::new(EVENT_THROTTLE),
            config_failed: Throttle::new(EVENT_THROTTLE),
            allocation_failed: Throttle::new(EVENT_THROTTLE),
        }
    }
}

/// Starts the radio, retrying, then runs the policy forever. `boot_hz` is the
/// frequency the board configured the radio for: the carrier a failed
/// `SET_FREQ` goes back to. A failed `SET_SPREADING_FACTOR` goes back to the
/// boot spreading factor, which every board's PHY takes from the same place.
pub async fn run<R: Radio>(mut radio: R, bus: &Bus, boot_hz: u32) -> ! {
    let mut machine = Machine::new();
    let mut stats = Stats::new(boot_hz);
    let mut started = false;
    for attempt in 0..RADIO_INIT_ATTEMPTS {
        if worked("init", radio.init().await) && worked("start_rx", radio.start_rx().await) {
            started = true;
            break;
        }
        if attempt.saturating_add(1) < RADIO_INIT_ATTEMPTS {
            Timer::after_millis(RADIO_INIT_RETRY_MS).await;
        }
    }
    if !started {
        machine.step(Input::InitFailed, now_ms());
    }
    bus.report(Report::Telemetry(Telemetry::ContinuousWaveActive(
        ContinuousWaveState::Off,
    )));
    loop {
        let in_cw = matches!(machine.state(), State::ContinuousWave { .. });
        let deadline = match machine.state() {
            State::ReArmWait { deadline_ms } | State::ContinuousWave { deadline_ms } => {
                Some(Instant::from_millis(deadline_ms))
            }
            _ => None,
        };
        let event = select4(
            async {
                if !in_cw {
                    bus.uplink.receive().await
                } else {
                    core::future::pending().await
                }
            },
            bus.radio_command.receive(),
            async {
                if started
                    && !in_cw
                    && !matches!(machine.state(), State::Failed | State::ReArmWait { .. })
                {
                    radio.irq().await
                } else {
                    core::future::pending().await
                }
            },
            async {
                match deadline {
                    Some(at) => Timer::at(at).await,
                    None => core::future::pending::<()>().await,
                }
            },
        )
        .await;
        match event {
            Either4::First(handle) => {
                uplink(&mut radio, &mut machine, &mut stats, bus, handle).await
            }
            Either4::Second(RadioCommand::SetFrequency {
                seq,
                hz,
                deadline_ms,
            }) => {
                change_link(
                    &mut radio,
                    &mut machine,
                    &mut stats,
                    bus,
                    (seq, Change::Frequency(hz), deadline_ms),
                )
                .await
            }
            Either4::Second(RadioCommand::SetSpreadingFactor {
                seq,
                sf,
                deadline_ms,
            }) => {
                change_link(
                    &mut radio,
                    &mut machine,
                    &mut stats,
                    bus,
                    (seq, Change::SpreadingFactor(sf), deadline_ms),
                )
                .await
            }
            Either4::Second(RadioCommand::ContinuousWave {
                seq,
                active,
                duration_s,
                deadline_ms,
            }) => {
                continuous_wave(
                    &mut radio,
                    &mut machine,
                    &mut stats,
                    bus,
                    (seq, active, duration_s, deadline_ms),
                )
                .await
            }
            Either4::Third(Ok(())) => packet(&mut radio, &mut machine, &mut stats, bus).await,
            Either4::Third(Err(error)) => {
                defmt::warn!("radio irq: {}", defmt::Debug2Format(&error));
                read_lost(&mut machine, &mut stats, bus);
            }
            Either4::Fourth(()) => on_timer(&mut radio, &mut machine, &mut stats, bus).await,
        }
    }
}

/// Clears `bus.tx_in_flight` on drop so timeouts or cancellations never leave it stuck.
struct TxGuard<'a>(&'a Bus);

impl Drop for TxGuard<'_> {
    fn drop(&mut self) {
        self.0.tx_in_flight.store(false, Ordering::Release);
    }
}

async fn uplink<R: Radio>(
    radio: &mut R,
    machine: &mut Machine,
    stats: &mut Stats,
    bus: &Bus,
    handle: Handle,
) {
    let depth = bus.uplink.len();
    bus.report(Report::Telemetry(Telemetry::UplinkQueueDepth(
        u32::try_from(depth).unwrap_or(u32::MAX),
    )));
    match machine.step(Input::Uplink, now_ms()) {
        Action::Send => {
            // A carrier or spreading factor left uncertain by a failed change
            // is put right first: a frame must never go out on a setting the
            // operator was told was refused.
            let on_carrier = settle(radio, stats).await;
            let mut packet = [0_u8; MAX_LORA_PAYLOAD];
            let len = bus
                .pool
                .lock(|pool| build_packet(pool.borrow().get(handle), &mut packet));
            let sent = match len.and_then(|len| packet.get(..len)) {
                Some(_) if !on_carrier => None,
                Some(bytes) => {
                    bus.tx_in_flight.store(true, Ordering::Release);
                    let _tx_guard = TxGuard(bus);
                    match with_timeout(TX_TIMEOUT, radio.send(bytes)).await {
                        Ok(result) => worked("send", result).then_some(bytes.len()),
                        Err(_timed_out) => {
                            defmt::warn!("radio send: timed out");
                            None
                        }
                    }
                }
                None => None,
            };
            bus.pool.lock(|pool| pool.borrow_mut().release(handle));
            match sent {
                Some(len) => {
                    machine.step(Input::TxDone, now_ms());
                    stats.bytes_sent = stats.bytes_sent.saturating_add(len as u64);
                    bus.report(Report::Telemetry(Telemetry::BytesSent(stats.bytes_sent)));
                    // A send that works ends the fault the throttles were guarding.
                    stats.send_failed.clear();
                    stats.config_failed.clear();
                }
                None => {
                    machine.step(Input::TxError, now_ms());
                    stats.send_failures = stats.send_failures.saturating_add(1);
                    bus.report(Report::Telemetry(Telemetry::SendFailures(
                        stats.send_failures,
                    )));
                    if stats.send_failed.allow() {
                        bus.report(Report::Event(Event::SendFailed { status: -1 }));
                    }
                }
            }
        }
        Action::DropFrame => {
            bus.pool.lock(|pool| pool.borrow_mut().release(handle));
            stats.send_failures = stats.send_failures.saturating_add(1);
            bus.report(Report::Telemetry(Telemetry::SendFailures(
                stats.send_failures,
            )));
            if stats.config_failed.allow() {
                bus.report(Report::Event(Event::ConfigurationFailed {
                    mode: LoRaMode::Transmit,
                }));
            }
        }
        _ => {
            // The machine takes an uplink frame in every state it can be in here.
            bus.pool.lock(|pool| pool.borrow_mut().release(handle));
        }
    }
}

/// Tunes to `hz` and notes whether the chip is on the confirmed carrier.
async fn tune<R: Radio>(radio: &mut R, stats: &mut Stats, hz: u32) -> bool {
    let tuned = worked("set_frequency", radio.set_frequency(hz).await);
    stats.carrier_dirty = !(tuned && hz == stats.confirmed_hz);
    tuned
}

/// Sets the spreading factor and notes whether the chip uses the confirmed one.
async fn set_sf<R: Radio>(radio: &mut R, stats: &mut Stats, sf: u8) -> bool {
    let set = worked("set_spreading_factor", radio.set_spreading_factor(sf).await);
    stats.sf_dirty = !(set && sf == stats.confirmed_sf);
    set
}

/// Puts the carrier and the spreading factor back to the confirmed ones, where
/// a failed or undone change left them uncertain. Both are tried, and it says
/// whether the chip is on the confirmed link.
async fn settle<R: Radio>(radio: &mut R, stats: &mut Stats) -> bool {
    let mut settled = true;
    if stats.carrier_dirty {
        let hz = stats.confirmed_hz;
        settled &= tune(radio, stats, hz).await;
    }
    if stats.sf_dirty {
        let sf = stats.confirmed_sf;
        settled &= set_sf(radio, stats, sf).await;
    }
    settled
}

/// A change to the link the operator asked for.
#[derive(Clone, Copy)]
enum Change {
    Frequency(u32),
    SpreadingFactor(u8),
}

async fn change_link<R: Radio>(
    radio: &mut R,
    machine: &mut Machine,
    stats: &mut Stats,
    bus: &Bus,
    (seq, change, deadline_ms): (u32, Change, u64),
) {
    // The sender gave up and told the operator it failed: do not run it now.
    // Its own timer fires at the deadline, so the deadline itself is late.
    if now_ms() >= deadline_ms {
        bus.radio_reply.signal((seq, false));
        return;
    }
    let input = match change {
        Change::Frequency(hz) => Input::SetFreq(hz),
        Change::SpreadingFactor(sf) => Input::SetSpreadingFactor(sf),
    };
    match machine.step(input, now_ms()) {
        Action::Retune(hz) => {
            let applied =
                tune(radio, stats, hz).await && worked("start_rx", radio.start_rx().await);
            // One that failed, or that ended after the sender gave up and told
            // the operator it failed, must leave the confirmed setting in
            // place: the report is the truth.
            let kept = applied && now_ms() < deadline_ms;
            if kept {
                stats.confirmed_hz = hz;
                stats.carrier_dirty = false;
            }
            conclude(radio, machine, stats, bus, (seq, kept)).await;
        }
        Action::SetSpreadingFactor(sf) => {
            let applied =
                set_sf(radio, stats, sf).await && worked("start_rx", radio.start_rx().await);
            let kept = applied && now_ms() < deadline_ms;
            if kept {
                stats.confirmed_sf = sf;
                stats.sf_dirty = false;
            }
            conclude(radio, machine, stats, bus, (seq, kept)).await;
        }
        _ => bus.radio_reply.signal((seq, false)),
    }
}

/// Ends a change: one that was not kept goes back to the confirmed link, and
/// the sender gets the answer.
async fn conclude<R: Radio>(
    radio: &mut R,
    machine: &mut Machine,
    stats: &mut Stats,
    bus: &Bus,
    (seq, kept): (u32, bool),
) {
    if !kept {
        let restored = settle(radio, stats).await && worked("start_rx", radio.start_rx().await);
        if !restored {
            // The re-arm sets the link right again before it starts RX.
            machine.step(Input::RetuneFailed, now_ms());
        }
    }
    bus.radio_reply.signal((seq, kept));
}

async fn packet<R: Radio>(radio: &mut R, machine: &mut Machine, stats: &mut Stats, bus: &Bus) {
    let mut buf = [0_u8; 255];
    let meta = match radio.read_packet(&mut buf).await {
        Ok(Some(meta)) => meta,
        Ok(None) => {
            machine.step(Input::NoPacket, now_ms());
            return;
        }
        Err(error) => {
            defmt::warn!("radio read_packet: {}", defmt::Debug2Format(&error));
            read_lost(machine, stats, bus);
            return;
        }
    };
    if machine.step(Input::Packet, now_ms()) != Action::Deliver {
        return;
    }
    let Some(received) = buf.get(..meta.len) else {
        return;
    };
    // A packet shorter than the link header is dropped: today's firmware
    // subtracts 4 from its size and underflows.
    let Some(payload) = strip_header(received) else {
        return;
    };
    let mut downlink = Packet {
        len: payload.len(),
        bytes: [0; MAX_LORA_PAYLOAD],
    };
    if let Some(dst) = downlink.bytes.get_mut(..payload.len()) {
        dst.copy_from_slice(payload);
    }
    // The host reading again ends the fault the throttle was guarding.
    if bus.delivered.signaled() {
        bus.delivered.reset();
        stats.allocation_failed.clear();
    }
    if bus.downlink.try_send(downlink).is_ok() {
        stats.bytes_received = stats.bytes_received.saturating_add(payload.len() as u64);
        bus.report(Report::Telemetry(Telemetry::BytesReceived(
            stats.bytes_received,
        )));
    } else if stats.allocation_failed.allow() {
        // The host is not reading the data port: the whole packet is dropped.
        bus.report(Report::Event(Event::AllocationFailed {
            size: payload.len() as u64,
        }));
    }
    bus.report(Report::Telemetry(Telemetry::LastRssi(meta.rssi_dbm)));
    bus.report(Report::Telemetry(Telemetry::LastSnr(meta.snr_db)));
}

/// A packet could not be read, or the interrupt pin failed. The chip may
/// still hold its interrupt line high, so waiting on it again would spin:
/// leave the listening state, restart RX after the delay (which clears the
/// flags) and say so. Failures in a row end in a reset.
fn read_lost(machine: &mut Machine, stats: &mut Stats, bus: &Bus) {
    if machine.step(Input::RxLost, now_ms()) == Action::Reset {
        panic!("radio kept failing to read packets");
    }
    if stats.config_failed.allow() {
        bus.report(Report::Event(Event::ConfigurationFailed {
            mode: LoRaMode::Receive,
        }));
    }
}

async fn continuous_wave<R: Radio>(
    radio: &mut R,
    machine: &mut Machine,
    stats: &mut Stats,
    bus: &Bus,
    (seq, active, duration_s, deadline_ms): (u32, bool, u32, u64),
) {
    if now_ms() >= deadline_ms {
        bus.radio_reply.signal((seq, false));
        return;
    }
    if active {
        if !radio.supports_cw() {
            bus.report(Report::Event(Event::ContinuousWaveRejected {
                reason: ContinuousWaveRejectReason::Unsupported,
            }));
            bus.radio_reply.signal((seq, false));
            return;
        }
        let bounded_s = duration_s.min(MAX_CW_DURATION_S);
        let duration_ms = u64::from(bounded_s).saturating_mul(1_000);
        match machine.step(Input::StartCw { duration_ms }, now_ms()) {
            Action::StartCw => {
                let ready = settle(radio, stats).await;
                if ready && worked("start_cw", radio.start_cw().await) {
                    bus.report(Report::Event(Event::ContinuousWaveChanged {
                        state: ContinuousWaveState::On,
                        duration_s: bounded_s,
                    }));
                    bus.report(Report::Telemetry(Telemetry::ContinuousWaveActive(
                        ContinuousWaveState::On,
                    )));
                    bus.radio_reply.signal((seq, true));
                } else {
                    machine.step(Input::StopCw, now_ms());
                    let stopped = worked("stop_cw", radio.stop_cw().await);
                    let settled = settle(radio, stats).await;
                    let resumed = stopped && settled && worked("start_rx", radio.start_rx().await);
                    if !resumed {
                        machine.step(Input::RetuneFailed, now_ms());
                    }
                    bus.report(Report::Event(Event::ContinuousWaveRejected {
                        reason: ContinuousWaveRejectReason::RadioFailed,
                    }));
                    bus.report(Report::Telemetry(Telemetry::ContinuousWaveActive(
                        ContinuousWaveState::Off,
                    )));
                    bus.radio_reply.signal((seq, false));
                }
            }
            Action::RejectCwBusy => {
                bus.report(Report::Event(Event::ContinuousWaveRejected {
                    reason: ContinuousWaveRejectReason::RadioBusy,
                }));
                bus.radio_reply.signal((seq, false));
            }
            Action::RejectCwFailed => {
                bus.report(Report::Event(Event::ContinuousWaveRejected {
                    reason: ContinuousWaveRejectReason::RadioFailed,
                }));
                bus.radio_reply.signal((seq, false));
            }
            _ => bus.radio_reply.signal((seq, false)),
        }
    } else {
        if machine.step(Input::StopCw, now_ms()) == Action::StopCw {
            stop_cw_and_resume(radio, machine, stats, bus).await;
        }
        bus.radio_reply.signal((seq, true));
    }
}

async fn stop_cw_and_resume<R: Radio>(
    radio: &mut R,
    machine: &mut Machine,
    stats: &mut Stats,
    bus: &Bus,
) {
    let stopped = worked("stop_cw", radio.stop_cw().await);
    let settled = settle(radio, stats).await;
    let resumed = stopped && settled && worked("start_rx", radio.start_rx().await);
    if !resumed {
        machine.step(Input::RetuneFailed, now_ms());
    }
    bus.report(Report::Event(Event::ContinuousWaveChanged {
        state: ContinuousWaveState::Off,
        duration_s: 0,
    }));
    bus.report(Report::Telemetry(Telemetry::ContinuousWaveActive(
        ContinuousWaveState::Off,
    )));
}

async fn on_timer<R: Radio>(radio: &mut R, machine: &mut Machine, stats: &mut Stats, bus: &Bus) {
    match machine.step(Input::Tick, now_ms()) {
        Action::StartRx => rearm(radio, machine, stats, bus).await,
        Action::StopCw => stop_cw_and_resume(radio, machine, stats, bus).await,
        _ => {}
    }
}

async fn rearm<R: Radio>(radio: &mut R, machine: &mut Machine, stats: &mut Stats, bus: &Bus) {
    // A carrier or spreading factor left uncertain by a change is put right
    // before RX starts.
    let ready = settle(radio, stats).await;
    let input = if ready && worked("start_rx", radio.start_rx().await) {
        Input::RxStarted
    } else {
        Input::RxStartFailed
    };
    match machine.step(input, now_ms()) {
        Action::RxRetry => {
            if stats.config_failed.allow() {
                bus.report(Report::Event(Event::ConfigurationFailed {
                    mode: LoRaMode::Receive,
                }));
            }
        }
        Action::Reset => panic!("radio did not restart RX"),
        _ => {}
    }
}
