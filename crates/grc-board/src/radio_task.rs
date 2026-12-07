//! The radio task: sends uplink frames, delivers received packets and retunes
//! on command. The policy is `grc_stick::radio::Machine`; this file awaits the
//! real events and carries out the action it returns.

use crate::bus::{Bus, Packet, RadioCommand, now_ms};
use embassy_futures::select::{Either4, select4};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use grc_fprime::{Event, LoRaMode, Telemetry};
use grc_radio::Radio;
use grc_stick::config::{
    EVENT_THROTTLE, MAX_LORA_PAYLOAD, RADIO_INIT_ATTEMPTS, RADIO_INIT_RETRY_MS,
};
use grc_stick::control::Report;
use grc_stick::link::{build_packet, strip_header};
use grc_stick::pool::Handle;
use grc_stick::radio::{Action, Input, Machine, State};
use grc_stick::throttle::Throttle;

/// Longest a send may take: more than the air time of the largest frame at
/// SF9, so only a chip that never signals TX done trips it.
const TX_TIMEOUT: Duration = Duration::from_secs(4);

/// The radio's counters and the throttles on its events.
struct Stats {
    bytes_sent: u64,
    bytes_received: u64,
    send_failures: u32,
    send_failed: Throttle,
    config_failed: Throttle,
    allocation_failed: Throttle,
}

impl Stats {
    const fn new() -> Self {
        Self {
            bytes_sent: 0,
            bytes_received: 0,
            send_failures: 0,
            send_failed: Throttle::new(EVENT_THROTTLE),
            config_failed: Throttle::new(EVENT_THROTTLE),
            allocation_failed: Throttle::new(EVENT_THROTTLE),
        }
    }
}

/// Starts the radio, retrying, then runs the policy forever.
pub async fn run<R: Radio>(mut radio: R, bus: &Bus) -> ! {
    let mut machine = Machine::new();
    let mut stats = Stats::new();
    let mut started = false;
    for attempt in 0..RADIO_INIT_ATTEMPTS {
        if radio.init().await.is_ok() && radio.start_rx().await.is_ok() {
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
    loop {
        let deadline = match machine.state() {
            State::ReArmWait { deadline_ms } => Some(Instant::from_millis(deadline_ms)),
            _ => None,
        };
        let event = select4(
            bus.uplink.receive(),
            bus.radio_command.receive(),
            async {
                if started && !matches!(machine.state(), State::Failed | State::ReArmWait { .. }) {
                    radio.irq().await;
                } else {
                    core::future::pending::<()>().await;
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
            }) => retune(&mut radio, &mut machine, bus, (seq, hz, deadline_ms)).await,
            Either4::Third(()) => packet(&mut radio, &mut machine, &mut stats, bus).await,
            Either4::Fourth(()) => rearm(&mut radio, &mut machine, &mut stats, bus).await,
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
            let mut packet = [0_u8; MAX_LORA_PAYLOAD];
            let len = bus
                .pool
                .lock(|pool| build_packet(pool.borrow().get(handle), &mut packet));
            let sent = match len.and_then(|len| packet.get(..len)) {
                Some(bytes) => with_timeout(TX_TIMEOUT, radio.send(bytes))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .map(|()| bytes.len()),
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

async fn retune<R: Radio>(
    radio: &mut R,
    machine: &mut Machine,
    bus: &Bus,
    (seq, hz, deadline_ms): (u32, u32, u64),
) {
    // The sender gave up and told the operator it failed: do not run it now.
    if now_ms() > deadline_ms {
        bus.radio_reply.signal((seq, false));
        return;
    }
    match machine.step(Input::SetFreq(hz), now_ms()) {
        Action::Retune(hz) => {
            let previous = radio.frequency_hz();
            let mut retuned =
                radio.set_frequency(hz).await.is_ok() && radio.start_rx().await.is_ok();
            // The sender gave up while the radio was busy and told the operator
            // it failed: put the old carrier back, so the report is true.
            if retuned && now_ms() > deadline_ms {
                retuned = false;
                let restored =
                    radio.set_frequency(previous).await.is_ok() && radio.start_rx().await.is_ok();
                if !restored {
                    machine.step(Input::RetuneFailed, now_ms());
                }
            } else if !retuned {
                machine.step(Input::RetuneFailed, now_ms());
            }
            bus.radio_reply.signal((seq, retuned));
        }
        _ => bus.radio_reply.signal((seq, false)),
    }
}

async fn packet<R: Radio>(radio: &mut R, machine: &mut Machine, stats: &mut Stats, bus: &Bus) {
    let mut buf = [0_u8; 255];
    let meta = match radio.read_packet(&mut buf).await {
        Ok(Some(meta)) => meta,
        Ok(None) => return,
        Err(_) => {
            // The chip may still hold its interrupt line high, so waiting on
            // it again would spin: leave the listening state, restart RX
            // after the delay (which clears the flags) and say so.
            machine.step(Input::RetuneFailed, now_ms());
            if stats.config_failed.allow() {
                bus.report(Report::Event(Event::ConfigurationFailed {
                    mode: LoRaMode::Receive,
                }));
            }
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

async fn rearm<R: Radio>(radio: &mut R, machine: &mut Machine, stats: &mut Stats, bus: &Bus) {
    if machine.step(Input::Tick, now_ms()) != Action::StartRx {
        return;
    }
    let input = if radio.start_rx().await.is_ok() {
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
