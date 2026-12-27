//! The radio task: sends uplink frames, delivers received packets and retunes
//! on command. The policy is `grc_stick::radio::Machine`; this file awaits the
//! real events and carries out the action it returns.

use crate::bus::{Bus, Packet, RadioRequest, now_ms};
use core::sync::atomic::{AtomicU32, Ordering};
use embassy_futures::select::{Either4, select4};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use grc_fprime::{
    ContinuousWaveRejectReason, ContinuousWaveState, Event, LoRaMode, SendFailureCause, Telemetry,
    TransmitState,
};
use grc_radio::{ErrorKind, Radio, RadioErrorKind};
use grc_stick::config::{
    BOOT_SPREADING_FACTOR, EVENT_THROTTLE, MAX_LORA_PAYLOAD, RADIO_INIT_ATTEMPTS,
    RADIO_INIT_RETRY_MS,
};
use grc_stick::control::{RadioOp, Report};
use grc_stick::link::{build_packet, strip_header};
use grc_stick::pool::Handle;
use grc_stick::radio::{Action, Input, Machine, State};
use grc_stick::throttle::Throttle;

/// Longest a send may take: more than the air time of the largest frame at
/// SF9, so only a chip that never signals TX done trips it.
const TX_TIMEOUT: Duration = Duration::from_secs(4);

/// One-shot TX timeout injector for HIL tests (#29, #102). Set to 1
/// over SWD (`probe-rs write b32 <addr> 1`); never exposed on USB.
#[used]
#[unsafe(no_mangle)]
static GRC_INJECT_TX_TIMEOUT: AtomicU32 = AtomicU32::new(0);

const fn failure_cause(kind: RadioErrorKind) -> SendFailureCause {
    match kind {
        RadioErrorKind::Spi => SendFailureCause::SpiError,
        RadioErrorKind::Pin => SendFailureCause::PinError,
        RadioErrorKind::Busy => SendFailureCause::RadioBusy,
        RadioErrorKind::Chip => SendFailureCause::ChipError,
        RadioErrorKind::Unsupported => SendFailureCause::Unsupported,
    }
}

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
    /// The transmit power the operator was last told is set: the driver's
    /// boot one, then each `SET_TX_POWER` that was reported as done.
    confirmed_dbm: i8,
    /// The chip may use another power than `confirmed_dbm`.
    power_dirty: bool,
    bytes_sent: u64,
    bytes_received: u64,
    send_failures: u32,
    tx_dropped: u32,
    send_failed: Throttle,
    config_failed: Throttle,
    allocation_failed: Throttle,
    tx_dropped_throttle: Throttle,
}

impl Stats {
    const fn new(boot_hz: u32, boot_dbm: i8) -> Self {
        Self {
            confirmed_hz: boot_hz,
            carrier_dirty: false,
            confirmed_sf: BOOT_SPREADING_FACTOR,
            sf_dirty: false,
            confirmed_dbm: boot_dbm,
            power_dirty: false,
            bytes_sent: 0,
            bytes_received: 0,
            send_failures: 0,
            tx_dropped: 0,
            send_failed: Throttle::new(EVENT_THROTTLE),
            config_failed: Throttle::new(EVENT_THROTTLE),
            allocation_failed: Throttle::new(EVENT_THROTTLE),
            tx_dropped_throttle: Throttle::new(EVENT_THROTTLE),
        }
    }
}

/// Starts the radio, retrying, then runs the policy forever. `boot_hz` is the
/// frequency the board configured the radio for: the carrier a failed
/// `SET_FREQ` goes back to. A failed `SET_SPREADING_FACTOR` goes back to the
/// boot spreading factor, which every board's PHY takes from the same place,
/// and a failed `SET_TX_POWER` to the power the driver booted with.
pub async fn run<R: Radio>(mut radio: R, bus: &Bus, boot_hz: u32) -> ! {
    let mut machine = Machine::new();
    let mut stats = Stats::new(boot_hz, radio.tx_power_dbm());
    bus.report(Report::Telemetry(Telemetry::TransmitState(
        TransmitState::Enabled,
    )));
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
    if started {
        bus.report(Report::Telemetry(Telemetry::TxPower(stats.confirmed_dbm)));
    } else {
        machine.step(Input::InitFailed, now_ms());
    }
    bus.report(Report::Telemetry(Telemetry::ContinuousWaveActive(
        ContinuousWaveState::Off,
    )));
    loop {
        let deadline = machine.deadline_ms().map(Instant::from_millis);
        let event = select4(
            bus.radio_command.receive(),
            async {
                if machine.accepts_uplink() {
                    bus.uplink.receive().await
                } else {
                    core::future::pending().await
                }
            },
            async {
                if machine.accepts_irq() {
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
            Either4::First(req) => {
                handle_command(&mut radio, &mut machine, &mut stats, bus, req).await
            }
            Either4::Second(handle) => {
                uplink(&mut radio, &mut machine, &mut stats, bus, handle).await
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
            // A carrier, spreading factor or power left uncertain by a failed
            // change is put right first: a frame must never go out on a
            // setting the operator was told was refused.
            let on_carrier = settle(radio, stats).await;
            let mut packet = [0_u8; MAX_LORA_PAYLOAD];
            let len = bus
                .pool
                .lock(|pool| build_packet(pool.borrow().get(handle), &mut packet));
            let sent: Result<usize, SendFailureCause> = match len.and_then(|len| packet.get(..len))
            {
                Some(_) if !on_carrier => Err(SendFailureCause::CarrierUnsettled),
                Some(_) if GRC_INJECT_TX_TIMEOUT.swap(0, Ordering::AcqRel) != 0 => {
                    defmt::warn!("radio send: timed out (injected)");
                    Err(SendFailureCause::TxTimeout)
                }
                Some(bytes) => match with_timeout(TX_TIMEOUT, radio.send(bytes)).await {
                    Ok(Ok(())) => Ok(bytes.len()),
                    Ok(Err(error)) => {
                        defmt::warn!("radio send: {}", defmt::Debug2Format(&error));
                        Err(failure_cause(error.kind()))
                    }
                    Err(_timed_out) => {
                        defmt::warn!("radio send: timed out");
                        Err(SendFailureCause::TxTimeout)
                    }
                },
                None => Err(SendFailureCause::InvalidPayload),
            };
            bus.pool.lock(|pool| pool.borrow_mut().release(handle));
            match sent {
                Ok(len) => {
                    machine.step(Input::TxDone, now_ms());
                    stats.bytes_sent = stats.bytes_sent.saturating_add(len as u64);
                    bus.report(Report::Telemetry(Telemetry::BytesSent(stats.bytes_sent)));
                    // A send that works ends the fault the throttles were guarding.
                    stats.send_failed.clear();
                    stats.config_failed.clear();
                }
                Err(cause) => {
                    machine.step(Input::TxError, now_ms());
                    stats.send_failures = stats.send_failures.saturating_add(1);
                    bus.report(Report::Telemetry(Telemetry::SendFailures(
                        stats.send_failures,
                    )));
                    if stats.send_failed.allow() {
                        bus.report(Report::Event(Event::SendFailed { status: cause }));
                    }
                }
            }
        }
        Action::DropTxDisabled => {
            bus.pool.lock(|pool| pool.borrow_mut().release(handle));
            stats.tx_dropped = stats.tx_dropped.saturating_add(1);
            if stats.tx_dropped_throttle.allow() {
                bus.report(Report::Event(Event::TransmitDropped {
                    dropped: stats.tx_dropped,
                }));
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

/// Sets the transmit power and notes whether the chip uses the confirmed one.
async fn set_power<R: Radio>(radio: &mut R, stats: &mut Stats, dbm: i8) -> bool {
    let set = worked("set_tx_power", radio.set_tx_power(dbm).await);
    stats.power_dirty = !(set && dbm == stats.confirmed_dbm);
    set
}

/// Puts the carrier, the spreading factor and the power back to the confirmed
/// ones, where a failed or undone change left them uncertain. Each is tried,
/// and it says whether the chip is on the confirmed link.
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
    if stats.power_dirty {
        let dbm = stats.confirmed_dbm;
        settled &= set_power(radio, stats, dbm).await;
    }
    settled
}

async fn handle_command<R: Radio>(
    radio: &mut R,
    machine: &mut Machine,
    stats: &mut Stats,
    bus: &Bus,
    req: RadioRequest,
) {
    // The sender gave up and told the operator it failed: do not run it now.
    // Its own timer fires at the deadline, so the deadline itself is late.
    if now_ms() >= req.deadline_ms {
        bus.radio_reply.signal((req.seq, false));
        return;
    }
    match req.op {
        RadioOp::SetFreq(hz) => {
            change_link(radio, machine, stats, bus, req, Input::SetFreq(hz)).await
        }
        RadioOp::SetSpreadingFactor(sf) => {
            change_link(
                radio,
                machine,
                stats,
                bus,
                req,
                Input::SetSpreadingFactor(sf),
            )
            .await
        }
        RadioOp::SetTxPower(dbm) => {
            change_link(radio, machine, stats, bus, req, Input::SetTxPower(dbm)).await
        }
        RadioOp::GetTxPower => {
            // A radio that never started took no power: there is none to report.
            let started = machine.state() != State::Failed;
            if started {
                report_tx_power(bus, stats.confirmed_dbm);
            }
            bus.radio_reply.signal((req.seq, started));
        }
        RadioOp::SetTransmit(enabled) => {
            set_transmit(radio, machine, stats, bus, req.seq, enabled).await
        }
        RadioOp::StartCw { duration_s } => {
            start_cw(
                radio,
                machine,
                stats,
                bus,
                req.seq,
                duration_s,
                req.deadline_ms,
            )
            .await
        }
        RadioOp::StopCw => stop_cw_command(radio, machine, stats, bus, req.seq).await,
    }
}

async fn change_link<R: Radio>(
    radio: &mut R,
    machine: &mut Machine,
    stats: &mut Stats,
    bus: &Bus,
    req: RadioRequest,
    input: Input,
) {
    match machine.step(input, now_ms()) {
        Action::Retune(hz) => {
            let applied =
                tune(radio, stats, hz).await && worked("start_rx", radio.start_rx().await);
            // One that failed, or that ended after the sender gave up and told
            // the operator it failed, must leave the confirmed setting in
            // place: the report is the truth.
            let kept = applied && now_ms() < req.deadline_ms;
            if kept {
                stats.confirmed_hz = hz;
                stats.carrier_dirty = false;
            }
            conclude(radio, machine, stats, bus, (req.seq, kept)).await;
        }
        Action::SetSpreadingFactor(sf) => {
            let applied =
                set_sf(radio, stats, sf).await && worked("start_rx", radio.start_rx().await);
            let kept = applied && now_ms() < req.deadline_ms;
            if kept {
                stats.confirmed_sf = sf;
                stats.sf_dirty = false;
            }
            conclude(radio, machine, stats, bus, (req.seq, kept)).await;
        }
        Action::SetTxPower(dbm) => {
            let applied =
                set_power(radio, stats, dbm).await && worked("start_rx", radio.start_rx().await);
            let kept = applied && now_ms() < req.deadline_ms;
            if kept {
                stats.confirmed_dbm = dbm;
                stats.power_dirty = false;
                report_tx_power(bus, dbm);
            }
            conclude(radio, machine, stats, bus, (req.seq, kept)).await;
        }
        _ => bus.radio_reply.signal((req.seq, false)),
    }
}

/// Reports the confirmed power: the value the driver wrote and the chip took
/// without error, since neither chip family reads its output power back.
fn report_tx_power(bus: &Bus, dbm: i8) {
    bus.report(Report::Event(Event::TxPower { dbm }));
    bus.report(Report::Telemetry(Telemetry::TxPower(dbm)));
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

async fn set_transmit<R: Radio>(
    radio: &mut R,
    machine: &mut Machine,
    stats: &mut Stats,
    bus: &Bus,
    seq: u32,
    enabled: bool,
) {
    let ok = match machine.step(Input::SetTransmit(enabled), now_ms()) {
        Action::SetTransmit(enabled) => {
            if enabled {
                stats.tx_dropped_throttle.clear();
            }
            report_transmit_state(bus, enabled);
            true
        }
        Action::StopCwAndDisableTx => {
            let stopped = stop_cw_and_resume(radio, machine, stats, bus).await;
            report_transmit_state(bus, false);
            stopped
        }
        _ => false,
    };
    bus.radio_reply.signal((seq, ok));
}

fn report_transmit_state(bus: &Bus, enabled: bool) {
    let (event, state) = if enabled {
        (Event::TransmitEnabled, TransmitState::Enabled)
    } else {
        (Event::TransmitDisabled, TransmitState::Disabled)
    };
    bus.report(Report::Event(event));
    bus.report(Report::Telemetry(Telemetry::TransmitState(state)));
}

fn reject_cw(bus: &Bus, seq: u32, reason: ContinuousWaveRejectReason) {
    bus.report(Report::Event(Event::ContinuousWaveRejected { reason }));
    bus.radio_reply.signal((seq, false));
}

async fn start_cw<R: Radio>(
    radio: &mut R,
    machine: &mut Machine,
    stats: &mut Stats,
    bus: &Bus,
    seq: u32,
    duration_s: u32,
    deadline_ms: u64,
) {
    let duration_ms = u64::from(duration_s).saturating_mul(1_000);
    match machine.step(Input::StartCw { duration_ms }, now_ms()) {
        Action::StartCw => {
            let ready = settle(radio, stats).await;
            let started = ready && worked("start_cw", radio.start_cw().await);
            let kept = started && now_ms() < deadline_ms;
            if kept {
                bus.report(Report::Event(Event::ContinuousWaveChanged {
                    state: ContinuousWaveState::On,
                    duration_s,
                }));
                bus.report(Report::Telemetry(Telemetry::ContinuousWaveActive(
                    ContinuousWaveState::On,
                )));
                bus.radio_reply.signal((seq, true));
            } else {
                machine.step(Input::StopCw, now_ms());
                let _stopped = halt_cw_to_rx(radio, machine, stats).await;
                bus.report(Report::Telemetry(Telemetry::ContinuousWaveActive(
                    ContinuousWaveState::Off,
                )));
                reject_cw(bus, seq, ContinuousWaveRejectReason::RadioFailed);
            }
        }
        Action::ExtendCw => {
            bus.report(Report::Event(Event::ContinuousWaveChanged {
                state: ContinuousWaveState::On,
                duration_s,
            }));
            bus.radio_reply.signal((seq, true));
        }
        Action::RejectCw(reason) => reject_cw(bus, seq, reason),
        _ => bus.radio_reply.signal((seq, false)),
    }
}

async fn stop_cw_command<R: Radio>(
    radio: &mut R,
    machine: &mut Machine,
    stats: &mut Stats,
    bus: &Bus,
    seq: u32,
) {
    let ok = if machine.step(Input::StopCw, now_ms()) == Action::StopCw {
        stop_cw_and_resume(radio, machine, stats, bus).await
    } else {
        true
    };
    bus.radio_reply.signal((seq, ok));
}

/// Stops CW on the chip, settles link settings, and restarts RX. Returns
/// whether `stop_cw` itself succeeded.
async fn halt_cw_to_rx<R: Radio>(radio: &mut R, machine: &mut Machine, stats: &mut Stats) -> bool {
    let stopped = worked("stop_cw", radio.stop_cw().await);
    let settled = settle(radio, stats).await;
    let resumed = stopped && settled && worked("start_rx", radio.start_rx().await);
    if !resumed {
        machine.step(Input::RetuneFailed, now_ms());
    }
    stopped
}

async fn stop_cw_and_resume<R: Radio>(
    radio: &mut R,
    machine: &mut Machine,
    stats: &mut Stats,
    bus: &Bus,
) -> bool {
    let stopped = halt_cw_to_rx(radio, machine, stats).await;
    if stopped {
        bus.report(Report::Event(Event::ContinuousWaveChanged {
            state: ContinuousWaveState::Off,
            duration_s: 0,
        }));
        bus.report(Report::Telemetry(Telemetry::ContinuousWaveActive(
            ContinuousWaveState::Off,
        )));
    }
    stopped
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
    bus.report(Report::Telemetry(Telemetry::LastFreqError(
        meta.freq_error_hz,
    )));
}

/// A packet could not be read, or the interrupt pin failed. The chip may
/// still hold its interrupt line high, so waiting on it again would spin:
/// leave the listening state, restart RX after the delay (which clears the
/// flags) and say so. Failures in a row end in a reset.
fn read_lost(machine: &mut Machine, stats: &mut Stats, bus: &Bus) {
    if machine.step(Input::RxLost, now_ms()) == Action::Reset {
        #[allow(clippy::panic)]
        // intentional chip reset via panic handler after repeated RX read failures
        {
            panic!("radio kept failing to read packets");
        }
    }
    if stats.config_failed.allow() {
        bus.report(Report::Event(Event::ConfigurationFailed {
            mode: LoRaMode::Receive,
        }));
    }
}

async fn on_timer<R: Radio>(radio: &mut R, machine: &mut Machine, stats: &mut Stats, bus: &Bus) {
    match machine.step(Input::Tick, now_ms()) {
        Action::StartRx => rearm(radio, machine, stats, bus).await,
        Action::StopCw => {
            let _stopped = stop_cw_and_resume(radio, machine, stats, bus).await;
        }
        _ => {}
    }
}

async fn rearm<R: Radio>(radio: &mut R, machine: &mut Machine, stats: &mut Stats, bus: &Bus) {
    // A carrier, spreading factor or power left uncertain by a change is put
    // right before RX starts.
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
        #[allow(clippy::panic)]
        // intentional chip reset via panic handler when RX cannot be restarted
        Action::Reset => panic!("radio did not restart RX"),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::pin::pin;
    use embassy_futures::poll_once;
    use embassy_time::MockDriver;
    use grc_radio::fake::FakeRadio;
    use grc_stick::config::{BOOT_FREQUENCY_HZ, RX_REARM_DELAY_MS};

    #[test]
    fn injected_tx_timeout_fires_once_and_recovers_on_next_frame() {
        let _clock = crate::MOCK_CLOCK_LOCK.lock().unwrap();
        let bus = Bus::new();
        let radio = FakeRadio::new();
        let mut task = pin!(run(radio, &bus, BOOT_FREQUENCY_HZ));
        assert!(poll_once(task.as_mut()).is_pending());

        GRC_INJECT_TX_TIMEOUT.store(1, Ordering::Release);
        let first = bus.pool.lock(|p| p.borrow_mut().store(&[1, 2, 3])).unwrap();
        bus.uplink.try_send(first).unwrap();
        assert!(poll_once(task.as_mut()).is_pending());
        assert_eq!(GRC_INJECT_TX_TIMEOUT.load(Ordering::Acquire), 0);

        let mut saw_timeout = false;
        let mut saw_failure_count = false;
        while let Ok(report) = bus.reports.try_receive() {
            match report {
                Report::Event(Event::SendFailed {
                    status: SendFailureCause::TxTimeout,
                }) => saw_timeout = true,
                Report::Telemetry(Telemetry::SendFailures(1)) => saw_failure_count = true,
                _ => {}
            }
        }
        assert!(saw_timeout);
        assert!(saw_failure_count);

        MockDriver::get().advance(Duration::from_millis(RX_REARM_DELAY_MS));
        assert!(poll_once(task.as_mut()).is_pending());

        let second = bus.pool.lock(|p| p.borrow_mut().store(&[4, 5, 6])).unwrap();
        bus.uplink.try_send(second).unwrap();
        assert!(poll_once(task.as_mut()).is_pending());

        let mut saw_bytes_sent = false;
        while let Ok(report) = bus.reports.try_receive() {
            if let Report::Telemetry(Telemetry::BytesSent(n)) = report {
                saw_bytes_sent = n > 0;
            }
            assert!(!matches!(report, Report::Event(Event::SendFailed { .. })));
        }
        assert!(saw_bytes_sent);
    }
}
