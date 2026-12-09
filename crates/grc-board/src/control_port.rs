//! The control port (`if00`): the GDS's commands in, TM frames out.

use crate::board::Board;
use crate::bus::{Bus, RadioCommand, ResetKind, now_ms};
use core::sync::atomic::Ordering;
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_time::{Duration, Instant, Timer, with_deadline, with_timeout};
use embassy_usb::class::cdc_acm::{Receiver, Sender};
use embassy_usb::driver::Driver;
use grc_ccsds::{SCID, Step, TM_FRAME_LEN, TcFrameDetector, parse_tc_packet, tc_frame_payload};
use grc_fprime::{Command, ContinuousWaveRejectReason, Event, Telemetry, decode_command};
use grc_stick::config::{
    BOOT_FREQUENCY_HZ, BOOT_SPREADING_FACTOR, RESET_FLUSH_DEADLINE_MS, SET_FREQ_REPLY_MS,
};
use grc_stick::control::{Control, Effect, Report};
use grc_stick::downlink::Downlink;

const PACKET: usize = 64;

/// The SCID in a TC frame's first two header bytes.
fn scid_of(frame: &[u8]) -> Option<u16> {
    let [a, b, ..] = frame else { return None };
    Some(u16::from_be_bytes([*a, *b]) & 0x03FF)
}

/// Reads GDS commands and runs them. The board gives the key, the `SET_FREQ`
/// range of its radio module, and whether it can reboot into its bootloader.
pub async fn receive<D: Driver<'static>>(
    mut port: Receiver<'static, D>,
    bus: &Bus,
    board: Board,
) -> ! {
    let mut detector = TcFrameDetector::new();
    let control = Control::new(board.chip_id.key(), board.frequency_range_hz)
        .with_identity(board.board_name, board.version);
    let mut seq = 0u32;
    let mut control = if board.bootloader.is_some() {
        control
    } else {
        control.without_bootloader_entry()
    };
    let mut chunk = [0_u8; PACKET];
    loop {
        port.wait_connection().await;
        while let Ok(len) = port.read_packet(&mut chunk).await {
            if len > 0 {
                bus.host_connected.signal(());
            }
            let Some(bytes) = chunk.get(..len) else {
                continue;
            };
            let mut rest = bytes;
            while !rest.is_empty() {
                let taken = detector.feed(rest);
                rest = rest.get(taken..).unwrap_or(&[]);
                run_frames(&mut detector, &mut control, &mut seq, bus).await;
            }
        }
    }
}

async fn run_frames(
    detector: &mut TcFrameDetector,
    control: &mut Control,
    seq: &mut u32,
    bus: &Bus,
) {
    loop {
        match detector.step() {
            Step::NeedMore => return,
            Step::Oversize(_) => {}
            Step::Frame(len) => {
                // Only frames for this spacecraft are commands; others are dropped.
                let command = {
                    let frame = detector.frame(len);
                    (scid_of(frame) == Some(SCID))
                        .then(|| {
                            tc_frame_payload(frame)
                                .and_then(parse_tc_packet)
                                .map(|p| decode_command(p.data))
                        })
                        .flatten()
                };
                detector.consume(len);
                if let Some(decoded) = command {
                    dispatch(control, seq, bus, decoded).await;
                }
            }
        }
    }
}

async fn dispatch(
    control: &mut Control,
    seq: &mut u32,
    bus: &Bus,
    decoded: Result<Command, grc_fprime::Rejection>,
) {
    let effect = control.handle(decoded, now_ms(), &mut |r| bus.report(r));
    match effect {
        Effect::None => {}
        Effect::SetFreq { freq_hz } => {
            let retuned = ask_radio(bus, seq, |seq, deadline_ms| RadioCommand::SetFrequency {
                seq,
                hz: freq_hz,
                deadline_ms,
            })
            .await;
            control.set_freq_done(retuned, &mut |r| bus.report(r));
        }
        Effect::SetSpreadingFactor { sf } => {
            let changed = ask_radio(bus, seq, |seq, deadline_ms| {
                RadioCommand::SetSpreadingFactor {
                    seq,
                    sf,
                    deadline_ms,
                }
            })
            .await;
            control.set_spreading_factor_done(changed, &mut |r| bus.report(r));
        }
        Effect::SetTransmit { enabled } => {
            let ok = ask_radio(bus, seq, |seq, deadline_ms| RadioCommand::SetTransmit {
                seq,
                enabled,
                deadline_ms,
            })
            .await;
            control.set_transmit_done(ok, &mut |r| bus.report(r));
        }
        Effect::SetContinuousWave { active, duration_s } => {
            if active && bus.tx_in_flight.load(Ordering::Acquire) {
                bus.report(Report::Event(Event::ContinuousWaveRejected {
                    reason: ContinuousWaveRejectReason::RadioBusy,
                }));
                control.set_continuous_wave_done(false, &mut |r| bus.report(r));
            } else {
                let ok = ask_radio(bus, seq, |seq, deadline_ms| RadioCommand::ContinuousWave {
                    seq,
                    active,
                    duration_s,
                    deadline_ms,
                })
                .await;
                control.set_continuous_wave_done(ok, &mut |r| bus.report(r));
            }
        }
        Effect::EnterBootsel => bus.reset.signal(ResetKind::Bootsel),
        Effect::Restart => bus.reset.signal(ResetKind::WarmRestart),
        Effect::FlushUplink => {
            let mut dropped = 0_u32;
            while let Ok(handle) = bus.uplink.try_receive() {
                bus.pool.lock(|pool| pool.borrow_mut().release(handle));
                dropped = dropped.saturating_add(1);
            }
            bus.report(Report::Telemetry(Telemetry::UplinkQueueDepth(0)));
            control.flush_uplink_done(dropped, &mut |r| bus.report(r));
        }
    }
}

/// Sends the radio task a command and waits for its answer: whether it did it.
/// `make` builds the command from its sequence number and the deadline.
async fn ask_radio(bus: &Bus, seq: &mut u32, make: impl FnOnce(u32, u64) -> RadioCommand) -> bool {
    *seq = seq.wrapping_add(1);
    let seq = *seq;
    bus.radio_reply.reset();
    // One deadline, handed to the radio and used for the wait, so the two
    // cannot differ. The wait covers the send too: the radio may be busy with
    // an earlier command.
    let deadline = Instant::now() + Duration::from_millis(SET_FREQ_REPLY_MS);
    let command = make(seq, deadline.as_millis());
    with_deadline(deadline, async {
        bus.radio_command.send(command).await;
        // Replies to earlier commands are skipped. Each one is consumed, so
        // the loop ends by reply or by the deadline.
        loop {
            let (reply_seq, ok) = bus.radio_reply.wait().await;
            if reply_seq == seq {
                break ok;
            }
        }
    })
    .await
    .unwrap_or(false)
}

async fn write_frame<D: Driver<'static>>(
    port: &mut Sender<'static, D>,
    frame: &[u8; TM_FRAME_LEN],
) -> bool {
    for chunk in frame.chunks(PACKET) {
        if port.write_packet(chunk).await.is_err() {
            return false;
        }
    }
    true
}

/// Moves what is queued into the frame, so the frame carries
/// `EnteringBootloader` or `Rebooting`. At most what is queued now: a busy
/// producer cannot hold the reset.
fn drain_reports(downlink: &mut Downlink, bus: &Bus, now_ms: u64) {
    for _ in 0..bus.reports.len() {
        match bus.reports.try_receive() {
            Ok(Report::Event(event)) => {
                // A frame this full is sent as it is: the reset must not wait.
                let _full: Result<(), grc_stick::downlink::Full> =
                    downlink.record_event(&event, now_ms);
            }
            Ok(Report::Telemetry(value)) => downlink.record_telemetry(value, now_ms),
            Err(_) => break,
        }
    }
}

/// Waits for USB enumeration and for the host to open the control port (DTR)
/// or send bytes, then briefly settles so boot reports are not discarded by an
/// unopened TTY driver.
async fn wait_for_host<D: Driver<'static>>(port: &mut Sender<'static, D>, bus: &Bus) {
    port.wait_connection().await;
    while !port.dtr() && !bus.host_connected.signaled() {
        let _woken: Either<(), ()> =
            select(Timer::after_millis(20), bus.host_connected.wait()).await;
    }
    if port.dtr() {
        Timer::after_millis(50).await;
    }
}

/// Packs reports into TM frames and writes them out. Also the one place that
/// warm-restarts the stick (`board.reset`) or reboots into the chip's
/// bootloader (`board.bootloader`), after the frame carrying `Rebooting` or
/// `EnteringBootloader` is out.
pub async fn transmit<D: Driver<'static>>(
    mut port: Sender<'static, D>,
    bus: &Bus,
    board: Board,
) -> ! {
    let mut downlink = Downlink::new();
    // The one clock the whole frame is timed by: milliseconds since boot, as
    // everywhere else.
    let now = now_ms;
    wait_for_host(&mut port, bus).await;
    let boot_ms = now();
    // Recorded right after USB connects so the first TM frame announces boot
    // defaults and firmware identity.
    let _booted: Result<(), grc_stick::downlink::Full> = downlink.record_event(
        &Event::Booted {
            freq_hz: BOOT_FREQUENCY_HZ,
            sf: BOOT_SPREADING_FACTOR,
        },
        boot_ms,
    );
    let _full: Result<(), grc_stick::downlink::Full> = downlink.record_event(
        &Event::BootVersion {
            board: board.board_name,
            version: board.version,
        },
        boot_ms,
    );
    downlink.record_telemetry(Telemetry::FirmwareVersion(board.version), boot_ms);
    loop {
        let deadline = downlink
            .deadline_ms()
            .map_or(Instant::MAX, Instant::from_millis);
        match select3(bus.reports.receive(), Timer::at(deadline), bus.reset.wait()).await {
            Either3::First(Report::Event(event)) => {
                if downlink.record_event(&event, now()).is_err() {
                    if let Some(frame) = downlink.take_frame(now()) {
                        // The host is gone or not reading: the frame is dropped, never half-sent twice.
                        let _dropped = write_frame(&mut port, frame).await;
                    }
                    // The frame is empty now, so this fits.
                    let _retry = downlink.record_event(&event, now());
                }
            }
            Either3::First(Report::Telemetry(value)) => downlink.record_telemetry(value, now()),
            Either3::Second(()) => {
                if let Some(frame) = downlink.take_frame(now()) {
                    // The host is gone or not reading: the frame is dropped, never half-sent twice.
                    let _dropped = write_frame(&mut port, frame).await;
                }
            }
            Either3::Third(kind) => {
                // A board without a bootloader never raises Bootsel; if it did,
                // the stick must not reboot on a request it cannot honour.
                let Some(reboot) = (match kind {
                    ResetKind::Bootsel => board.bootloader,
                    ResetKind::WarmRestart => Some(board.reset),
                }) else {
                    continue;
                };
                // Drain what is queued so `EnteringBootloader` or `Rebooting` is in the frame.
                drain_reports(&mut downlink, bus, now());
                let flush = async {
                    if let Some(frame) = downlink.take_frame(now()) {
                        // The host is gone or not reading: the frame is dropped, never half-sent twice.
                        if write_frame(&mut port, frame).await {
                            // `write_packet` returns as soon as the last 64-byte chunk is queued;
                            // a ZLP waits until the host ACKs that chunk, and a brief settle lets
                            // the host driver deliver the frame before the chip resets USB.
                            let _zlp = port.write_packet(&[]).await;
                            Timer::after_millis(100).await;
                        }
                    }
                };
                // An unread port must not block the reset the operator asked for.
                let _timed_out =
                    with_timeout(Duration::from_millis(RESET_FLUSH_DEADLINE_MS), flush).await;
                reboot();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embassy_futures::join::join;
    use embassy_futures::yield_now;
    use futures_executor::block_on;

    /// `defmt` needs a logger to link; the tests log nowhere.
    #[defmt::global_logger]
    struct NoLogger;

    defmt::timestamp!("");

    // SAFETY: it does nothing, so there is nothing to race on.
    unsafe impl defmt::Logger for NoLogger {
        fn acquire() {}
        unsafe fn flush() {}
        unsafe fn release() {}
        unsafe fn write(_bytes: &[u8]) {}
    }

    #[test]
    fn the_bootsel_drain_reads_past_a_telemetry_report() {
        let bus = Bus::new();
        bus.report(Report::Telemetry(grc_fprime::Telemetry::LastRssi(-80)));
        bus.report(Report::Event(Event::EnteringBootloader));
        drain_reports(&mut Downlink::new(), &bus, 0);
        assert_eq!(bus.reports.len(), 0);
    }

    #[test]
    fn the_restart_drain_queues_rebooting_into_the_frame() {
        let bus = Bus::new();
        bus.report(Report::Telemetry(grc_fprime::Telemetry::LastRssi(-80)));
        bus.report(Report::Event(Event::Rebooting));
        let mut downlink = Downlink::new();
        drain_reports(&mut downlink, &bus, 0);
        assert_eq!(bus.reports.len(), 0);
        assert!(downlink.take_frame(0).is_some());
    }

    #[test]
    fn restart_dispatch_signals_warm_restart_and_reports_rebooting() {
        let bus = Bus::new();
        let mut control = Control::new(1, (410_000_000, 493_000_000));
        let mut seq = 0;
        block_on(dispatch(&mut control, &mut seq, &bus, Ok(Command::Restart)));
        assert_eq!(bus.reset.try_take(), Some(ResetKind::WarmRestart));
        let mut saw_rebooting = false;
        while let Ok(report) = bus.reports.try_receive() {
            saw_rebooting |= matches!(report, Report::Event(Event::Rebooting));
            assert!(!matches!(
                report,
                Report::Event(Event::OpCodeCompleted { .. } | Event::OpCodeError { .. })
            ));
        }
        assert!(saw_rebooting);
    }

    #[test]
    fn a_late_reply_to_an_earlier_set_freq_is_not_taken_for_the_new_one() {
        let bus = Bus::new();
        let mut control = Control::new(1, (410_000_000, 493_000_000));
        let mut seq = 1;
        let command = Ok(Command::SetFreq {
            freq_hz: 437_000_000,
        });
        // The radio answers the earlier command (an old `seq`, success) before
        // it answers this one (failure).
        let radio = async {
            let (RadioCommand::SetFrequency { seq: this, .. }
            | RadioCommand::SetSpreadingFactor { seq: this, .. }
            | RadioCommand::SetTransmit { seq: this, .. }
            | RadioCommand::ContinuousWave { seq: this, .. }) = bus.radio_command.receive().await;
            bus.radio_reply.signal((this - 1, true));
            yield_now().await;
            bus.radio_reply.signal((this, false));
        };
        block_on(join(dispatch(&mut control, &mut seq, &bus, command), radio));
        let mut failed = false;
        while let Ok(report) = bus.reports.try_receive() {
            failed |= matches!(report, Report::Event(Event::OpCodeError { .. }));
            assert!(!matches!(
                report,
                Report::Event(Event::OpCodeCompleted { .. })
            ));
        }
        assert!(failed);
    }

    #[test]
    fn flush_uplink_drains_queue_releases_pool_and_keeps_in_flight_frame() {
        let bus = Bus::new();
        let mut control = Control::new(1, (410_000_000, 493_000_000));
        let mut seq = 0;

        let in_flight = bus
            .pool
            .lock(|pool| pool.borrow_mut().store(&[0xAA, 0xBB]))
            .unwrap();
        for i in 0..3_u8 {
            let handle = bus
                .pool
                .lock(|pool| pool.borrow_mut().store(&[i; 4]))
                .unwrap();
            bus.uplink.try_send(handle).unwrap();
        }
        assert_eq!(bus.uplink.len(), 3);
        assert_eq!(bus.pool.lock(|pool| pool.borrow().in_use()), 4);

        block_on(dispatch(
            &mut control,
            &mut seq,
            &bus,
            Ok(Command::FlushUplink),
        ));

        assert_eq!(bus.uplink.len(), 0);
        assert_eq!(bus.pool.lock(|pool| pool.borrow().in_use()), 1);
        assert!(
            bus.pool
                .lock(|pool| pool.borrow().get(in_flight) == [0xAA, 0xBB])
        );

        let mut saw_depth_zero = false;
        let mut saw_flushed_three = false;
        let mut saw_completed = false;
        while let Ok(report) = bus.reports.try_receive() {
            match report {
                Report::Telemetry(Telemetry::UplinkQueueDepth(0)) => saw_depth_zero = true,
                Report::Event(Event::QueueFlushed { dropped: 3 }) => saw_flushed_three = true,
                Report::Event(Event::OpCodeCompleted {
                    opcode: grc_fprime::opcode::FLUSH,
                }) => saw_completed = true,
                _ => {}
            }
        }
        assert!(saw_depth_zero);
        assert!(saw_flushed_three);
        assert!(saw_completed);
    }

    #[test]
    fn continuous_wave_on_while_tx_in_flight_is_rejected_immediately() {
        let bus = Bus::new();
        bus.tx_in_flight.store(true, Ordering::Release);
        let mut control = Control::new(1, (410_000_000, 493_000_000));
        let mut seq = 0;
        let command = Ok(Command::ContinuousWave {
            state: grc_fprime::ContinuousWaveState::On,
            duration_s: 5,
        });
        block_on(dispatch(&mut control, &mut seq, &bus, command));
        assert!(bus.radio_command.try_receive().is_err());
        let reports: [Option<Report>; 4] = core::array::from_fn(|_| bus.reports.try_receive().ok());
        assert!(reports.iter().any(|r| matches!(
            r,
            Some(Report::Event(Event::ContinuousWaveRejected {
                reason: ContinuousWaveRejectReason::RadioBusy,
            }))
        )));
        assert!(reports.iter().any(|r| matches!(
            r,
            Some(Report::Event(Event::OpCodeError {
                opcode: grc_fprime::opcode::CONTINUOUS_WAVE,
                response: grc_fprime::CmdResponse::ExecutionError,
            }))
        )));
    }
}
