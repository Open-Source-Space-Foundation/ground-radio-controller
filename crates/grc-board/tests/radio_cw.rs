//! Continuous-wave carrier control, timeout, safety interlock, and busy-rejection tests.

mod common;

use common::{
    Shared, SlowStartCw, calls, drain_reports, queue_frame, run_shared, send_cmd, send_request,
    serial,
};
use core::cell::RefCell;
use core::future::poll_fn;
use core::pin::pin;
use core::task::Poll;
use embassy_futures::poll_once;
use embassy_time::{Duration, MockDriver};
use grc_board::bus::Bus;
use grc_board::radio_task::run;
use grc_fprime::{ContinuousWaveRejectReason, ContinuousWaveState, Event, Telemetry};
use grc_radio::fake::{Call, Failure, FakeRadio};
use grc_radio::{Radio, RxMeta};
use grc_stick::config::{BOOT_FREQUENCY_HZ, MAX_CW_DURATION_S};
use grc_stick::control::{RadioOp, Report};

#[test]
fn continuous_wave_starts_and_stops_on_command() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(
        drain_reports(&bus).contains(&Report::Telemetry(Telemetry::ContinuousWaveActive(
            ContinuousWaveState::Off
        )))
    );

    assert!(send_cmd(
        &mut task,
        &bus,
        10,
        RadioOp::StartCw { duration_s: 10 }
    ));
    let on_reports = drain_reports(&bus);
    assert!(
        on_reports.contains(&Report::Event(Event::ContinuousWaveChanged {
            state: ContinuousWaveState::On,
            duration_s: 10,
        }))
    );
    assert!(
        on_reports.contains(&Report::Telemetry(Telemetry::ContinuousWaveActive(
            ContinuousWaveState::On,
        )))
    );

    assert!(send_cmd(&mut task, &bus, 11, RadioOp::StopCw));
    let off_reports = drain_reports(&bus);
    assert!(
        off_reports.contains(&Report::Event(Event::ContinuousWaveChanged {
            state: ContinuousWaveState::Off,
            duration_s: 0,
        }))
    );
    assert!(
        off_reports.contains(&Report::Telemetry(Telemetry::ContinuousWaveActive(
            ContinuousWaveState::Off,
        )))
    );
    assert_eq!(
        calls(&radio),
        [
            Call::Init,
            Call::StartRx,
            Call::StartCw,
            Call::StopCw,
            Call::StartRx,
        ]
    );
}

#[test]
fn continuous_wave_stops_automatically_at_duration() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());
    drain_reports(&bus);

    assert!(send_cmd(
        &mut task,
        &bus,
        20,
        RadioOp::StartCw { duration_s: 2 }
    ));
    drain_reports(&bus);

    MockDriver::get().advance(Duration::from_millis(1_999));
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(!calls(&radio).contains(&Call::StopCw));

    MockDriver::get().advance(Duration::from_millis(1));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(
        calls(&radio),
        [
            Call::Init,
            Call::StartRx,
            Call::StartCw,
            Call::StopCw,
            Call::StartRx,
        ]
    );
    let reports = drain_reports(&bus);
    assert!(
        reports.contains(&Report::Event(Event::ContinuousWaveChanged {
            state: ContinuousWaveState::Off,
            duration_s: 0,
        }))
    );
    assert!(
        reports.contains(&Report::Telemetry(Telemetry::ContinuousWaveActive(
            ContinuousWaveState::Off,
        )))
    );
}

#[test]
fn continuous_wave_clamps_duration_to_max() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());
    drain_reports(&bus);

    assert!(send_cmd(
        &mut task,
        &bus,
        21,
        RadioOp::StartCw {
            duration_s: MAX_CW_DURATION_S + 50,
        }
    ));
    let reports = drain_reports(&bus);
    assert!(
        reports.contains(&Report::Event(Event::ContinuousWaveChanged {
            state: ContinuousWaveState::On,
            duration_s: MAX_CW_DURATION_S,
        }))
    );

    MockDriver::get().advance(Duration::from_millis(
        u64::from(MAX_CW_DURATION_S) * 1_000 - 1,
    ));
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(!calls(&radio).contains(&Call::StopCw));

    MockDriver::get().advance(Duration::from_millis(1));
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(calls(&radio).contains(&Call::StopCw));
}

#[test]
fn continuous_wave_refresh_extends_deadline_without_restarting_hardware() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());

    assert!(send_cmd(
        &mut task,
        &bus,
        25,
        RadioOp::StartCw { duration_s: 2 }
    ));
    MockDriver::get().advance(Duration::from_millis(1_000));
    assert!(send_cmd(
        &mut task,
        &bus,
        26,
        RadioOp::StartCw { duration_s: 3 }
    ));

    let start_cw_count = calls(&radio)
        .into_iter()
        .filter(|c| *c == Call::StartCw)
        .count();
    assert_eq!(start_cw_count, 1);

    MockDriver::get().advance(Duration::from_millis(2_999));
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(!calls(&radio).contains(&Call::StopCw));

    MockDriver::get().advance(Duration::from_millis(1));
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(calls(&radio).contains(&Call::StopCw));
}

#[test]
fn continuous_wave_is_rejected_on_unsupported_radio() {
    let _clock = serial();
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.supports_cw = false;
    let radio = RefCell::new(fake);
    send_request(&bus, 22, RadioOp::StartCw { duration_s: 5 }, u64::MAX);
    run_shared(&radio, &bus, 1, 0);
    assert_eq!(bus.radio_reply.try_take(), Some((22, false)));
    assert!(!calls(&radio).contains(&Call::StartCw));
    assert!(
        drain_reports(&bus).contains(&Report::Event(Event::ContinuousWaveRejected {
            reason: ContinuousWaveRejectReason::Unsupported,
        }))
    );
}

#[test]
fn continuous_wave_reports_radio_failed_when_start_cw_fails() {
    let _clock = serial();
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_start_cw = true;
    let radio = RefCell::new(fake);
    send_request(&bus, 23, RadioOp::StartCw { duration_s: 5 }, u64::MAX);
    run_shared(&radio, &bus, 1, 0);
    assert_eq!(bus.radio_reply.try_take(), Some((23, false)));
    assert!(
        drain_reports(&bus).contains(&Report::Event(Event::ContinuousWaveRejected {
            reason: ContinuousWaveRejectReason::RadioFailed,
        }))
    );
    assert_eq!(calls(&radio).last(), Some(&Call::StartRx));
}

#[test]
fn late_start_cw_past_deadline_rolls_back_carrier() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let _slow = SlowStartCw::of(2_000);
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());
    drain_reports(&bus);

    send_request(
        &bus,
        27,
        RadioOp::StartCw { duration_s: 10 },
        embassy_time::Instant::now().as_millis() + 1_000,
    );
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((27, false)));
    assert!(calls(&radio).contains(&Call::StopCw));
    let reports = drain_reports(&bus);
    assert!(
        reports.contains(&Report::Event(Event::ContinuousWaveRejected {
            reason: ContinuousWaveRejectReason::RadioFailed,
        }))
    );
    assert!(
        !reports.contains(&Report::Event(Event::ContinuousWaveChanged {
            state: ContinuousWaveState::On,
            duration_s: 10,
        }))
    );
}

#[test]
fn failed_stop_cw_returns_error_and_does_not_claim_off() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());

    assert!(send_cmd(
        &mut task,
        &bus,
        28,
        RadioOp::StartCw { duration_s: 10 }
    ));
    drain_reports(&bus);

    radio.borrow_mut().fail_stop_cw = true;
    assert!(!send_cmd(&mut task, &bus, 29, RadioOp::StopCw));
    let reports = drain_reports(&bus);
    assert!(
        !reports.contains(&Report::Event(Event::ContinuousWaveChanged {
            state: ContinuousWaveState::Off,
            duration_s: 0,
        }))
    );
}

#[test]
fn continuous_wave_holds_uplink_frames_until_carrier_ends() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());

    assert!(send_cmd(
        &mut task,
        &bus,
        24,
        RadioOp::StartCw { duration_s: 2 }
    ));

    queue_frame(&bus);
    MockDriver::get().advance(Duration::from_millis(1_000));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(radio.borrow().sent_count(), 0);
    assert_eq!(bus.uplink.len(), 1);

    MockDriver::get().advance(Duration::from_millis(1_000));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(radio.borrow().sent_count(), 1);
    assert_eq!(bus.uplink.len(), 0);
    assert_eq!(
        calls(&radio),
        [
            Call::Init,
            Call::StartRx,
            Call::StartCw,
            Call::StopCw,
            Call::StartRx,
            Call::Send(7),
        ]
    );
}

#[test]
fn continuous_wave_is_rejected_when_transmit_is_disabled_and_stopped_by_tx_disable() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());

    assert!(send_cmd(&mut task, &bus, 30, RadioOp::SetTransmit(false)));
    drain_reports(&bus);

    assert!(!send_cmd(
        &mut task,
        &bus,
        31,
        RadioOp::StartCw { duration_s: 5 }
    ));
    assert!(!calls(&radio).contains(&Call::StartCw));
    assert!(
        drain_reports(&bus).contains(&Report::Event(Event::ContinuousWaveRejected {
            reason: ContinuousWaveRejectReason::TransmitDisabled,
        }))
    );

    assert!(send_cmd(&mut task, &bus, 32, RadioOp::SetTransmit(true)));
    assert!(send_cmd(
        &mut task,
        &bus,
        33,
        RadioOp::StartCw { duration_s: 5 }
    ));
    drain_reports(&bus);

    assert!(send_cmd(&mut task, &bus, 34, RadioOp::SetTransmit(false)));
    assert!(calls(&radio).contains(&Call::StopCw));
    let reports = drain_reports(&bus);
    assert!(
        reports.contains(&Report::Event(Event::ContinuousWaveChanged {
            state: ContinuousWaveState::Off,
            duration_s: 0,
        }))
    );
    assert!(reports.contains(&Report::Event(Event::TransmitDisabled)));
}

#[test]
fn continuous_wave_is_rejected_immediately_while_send_is_in_flight() {
    struct GatedSendRadio {
        release_send: RefCell<bool>,
        sends_completed: RefCell<u32>,
    }

    impl Radio for &GatedSendRadio {
        type Error = Failure;
        async fn init(&mut self) -> Result<(), Failure> {
            Ok(())
        }
        async fn send(&mut self, _payload: &[u8]) -> Result<(), Failure> {
            poll_fn(|_| {
                if *self.release_send.borrow() {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
            *self.sends_completed.borrow_mut() += 1;
            Ok(())
        }
        async fn set_frequency(&mut self, _hz: u32) -> Result<(), Failure> {
            Ok(())
        }
        async fn set_spreading_factor(&mut self, _sf: u8) -> Result<(), Failure> {
            Ok(())
        }
        async fn start_rx(&mut self) -> Result<(), Failure> {
            Ok(())
        }
        async fn irq(&mut self) -> Result<(), Failure> {
            core::future::pending().await
        }
        async fn read_packet(&mut self, _buf: &mut [u8]) -> Result<Option<RxMeta>, Failure> {
            Ok(None)
        }
        async fn start_cw(&mut self) -> Result<(), Failure> {
            Ok(())
        }
        async fn stop_cw(&mut self) -> Result<(), Failure> {
            Ok(())
        }
    }

    let _clock = serial();
    let bus = Bus::new();
    let radio = GatedSendRadio {
        release_send: RefCell::new(false),
        sends_completed: RefCell::new(0),
    };
    let mut task = pin!(run(&radio, &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());

    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(*radio.sends_completed.borrow(), 0);

    // Send StartCw while send() is still suspended: rejected immediately.
    assert!(!send_cmd(
        &mut task,
        &bus,
        40,
        RadioOp::StartCw { duration_s: 5 }
    ));
    assert!(
        drain_reports(&bus).contains(&Report::Event(Event::ContinuousWaveRejected {
            reason: ContinuousWaveRejectReason::RadioBusy,
        }))
    );
    assert_eq!(*radio.sends_completed.borrow(), 0);

    // Also queue a non-CW command mid-send and release send(): both complete cleanly.
    send_request(&bus, 41, RadioOp::SetTransmit(false), u64::MAX);
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(bus.radio_reply.try_take().is_none());

    *radio.release_send.borrow_mut() = true;
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(*radio.sends_completed.borrow(), 1);
    assert_eq!(bus.radio_reply.try_take(), Some((41, true)));
}
