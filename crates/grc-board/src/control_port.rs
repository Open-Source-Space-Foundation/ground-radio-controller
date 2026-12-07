//! The control port (`if00`): the GDS's commands in, TM frames out.

use crate::bus::{BOOTSEL, RADIO_COMMAND, RADIO_REPLY, REPORTS, RadioCommand, now_ms, report};
use embassy_futures::select::{Either3, select3};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use embassy_usb::class::cdc_acm::{Receiver, Sender};
use embassy_usb::driver::Driver;
use grc_ccsds::{SCID, Step, TM_FRAME_LEN, TcFrameDetector, parse_tc_packet, tc_frame_payload};
use grc_fprime::{Command, decode_command};
use grc_stick::config::{RESET_FLUSH_DEADLINE_MS, SET_FREQ_REPLY_MS};
use grc_stick::control::{Control, Effect, Report};
use grc_stick::downlink::Downlink;

const PACKET: usize = 64;

/// The SCID in a TC frame's first two header bytes.
fn scid_of(frame: &[u8]) -> Option<u16> {
    let [a, b, ..] = frame else { return None };
    Some(u16::from_be_bytes([*a, *b]) & 0x03FF)
}

/// Reads GDS commands and runs them. `range_hz` is the `SET_FREQ` range of
/// the board's radio module, and `bootloader_entry` whether it can reboot into
/// its bootloader on command.
pub async fn receive<D: Driver<'static>>(
    mut port: Receiver<'static, D>,
    key: u32,
    range_hz: (u32, u32),
    bootloader_entry: bool,
) -> ! {
    let mut detector = TcFrameDetector::new();
    let control = Control::new(key, range_hz);
    let mut seq = 0u32;
    let mut control = if bootloader_entry {
        control
    } else {
        control.without_bootloader_entry()
    };
    let mut chunk = [0_u8; PACKET];
    loop {
        port.wait_connection().await;
        while let Ok(len) = port.read_packet(&mut chunk).await {
            let Some(bytes) = chunk.get(..len) else {
                continue;
            };
            let mut rest = bytes;
            while !rest.is_empty() {
                let taken = detector.feed(rest);
                rest = rest.get(taken..).unwrap_or(&[]);
                run_frames(&mut detector, &mut control, &mut seq).await;
            }
        }
    }
}

async fn run_frames(detector: &mut TcFrameDetector, control: &mut Control, seq: &mut u32) {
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
                    dispatch(control, seq, decoded).await;
                }
            }
        }
    }
}

async fn dispatch(
    control: &mut Control,
    seq: &mut u32,
    decoded: Result<Command, grc_fprime::Rejection>,
) {
    let effect = control.handle(decoded, now_ms(), &mut report);
    match effect {
        Effect::None => {}
        Effect::SetFreq { freq_hz } => {
            *seq = seq.wrapping_add(1);
            let seq = *seq;
            RADIO_REPLY.reset();
            // The wait covers the send too: the radio may be busy with an
            // earlier command, and one deadline bounds the whole exchange.
            let retuned = with_timeout(Duration::from_millis(SET_FREQ_REPLY_MS), async {
                RADIO_COMMAND
                    .send(RadioCommand::SetFrequency { seq, hz: freq_hz })
                    .await;
                // Replies to earlier commands are skipped. Each one is
                // consumed, so the loop ends by reply or by the deadline.
                loop {
                    let (reply_seq, ok) = RADIO_REPLY.wait().await;
                    if reply_seq == seq {
                        break ok;
                    }
                }
            })
            .await
            .unwrap_or(false);
            control.set_freq_done(retuned, &mut report);
        }
        Effect::EnterBootsel => BOOTSEL.signal(()),
    }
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

/// Packs reports into TM frames and writes them out. Also the one place that
/// reboots into the chip's bootloader (`reboot`), after the frame carrying
/// `EnteringBootloader` is out.
pub async fn transmit<D: Driver<'static>>(mut port: Sender<'static, D>, reboot: fn() -> !) -> ! {
    let mut downlink = Downlink::new();
    let boot = Instant::now();
    let now = || Instant::now().duration_since(boot).as_millis();
    port.wait_connection().await;
    loop {
        let deadline = downlink
            .deadline_ms()
            .map_or(Instant::MAX, |ms| boot + Duration::from_millis(ms));
        match select3(REPORTS.receive(), Timer::at(deadline), BOOTSEL.wait()).await {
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
            Either3::Third(()) => {
                // Drain what is queued so `EnteringBootloader` is in the frame.
                while let Ok(Report::Event(event)) = REPORTS.try_receive() {
                    // A frame this full is sent as it is: the reset must not wait.
                    let _full: Result<(), grc_stick::downlink::Full> =
                        downlink.record_event(&event, now());
                }
                let flush = async {
                    if let Some(frame) = downlink.take_frame(now()) {
                        // The host is gone or not reading: the frame is dropped, never half-sent twice.
                        let _dropped = write_frame(&mut port, frame).await;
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
