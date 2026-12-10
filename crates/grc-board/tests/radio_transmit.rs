//! Receive-only (`TRANSMIT`) control and priority tests.

mod common;

use common::{
    Shared, calls, drain_reports, lora, queue_frame, send_cmd, send_request, serial, settle,
};
use core::cell::RefCell;
use core::pin::pin;
use embassy_futures::poll_once;
use embassy_time::{Duration, MockDriver};
use grc_board::bus::{Bus, Packet};
use grc_board::radio_task::run;
use grc_fprime::{Event, Telemetry, TransmitState};
use grc_radio::fake::{Call, FakeRadio};
use grc_stick::config::BOOT_FREQUENCY_HZ;
use grc_stick::control::{RadioOp, Report};

#[test]
fn radio_boots_reporting_transmit_enabled() {
    let _clock = serial();
    let bus = Bus::new();
    settle(FakeRadio::new(), &bus);
    let reports = drain_reports(&bus);
    assert!(
        reports.contains(&Report::Telemetry(Telemetry::TransmitState(
            TransmitState::Enabled
        )))
    );
}

#[test]
fn disabling_transmit_drops_uplinks_throttled_without_radiating_or_leaking_buffers() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));

    assert!(send_cmd(&mut task, &bus, 10, RadioOp::SetTransmit(false)));
    let toggle_reports = drain_reports(&bus);
    assert!(toggle_reports.contains(&Report::Event(Event::TransmitDisabled)));
    assert!(
        toggle_reports.contains(&Report::Telemetry(Telemetry::TransmitState(
            TransmitState::Disabled
        )))
    );

    for _ in 0..4 {
        queue_frame(&bus);
        assert!(poll_once(task.as_mut()).is_pending());
    }

    assert_eq!(bus.pool.lock(|pool| pool.borrow().in_use()), 0);
    assert!(!calls(&radio).iter().any(|c| matches!(c, Call::Send(_))));

    let drop_reports = drain_reports(&bus);
    assert!(
        !drop_reports
            .iter()
            .any(|r| matches!(r, Report::Telemetry(Telemetry::BytesSent(_))))
    );
    let dropped_events: Vec<u32> = drop_reports
        .iter()
        .filter_map(|r| match r {
            Report::Event(Event::TransmitDropped { dropped }) => Some(*dropped),
            _ => None,
        })
        .collect();
    assert_eq!(dropped_events, [1, 2]);
}

#[test]
fn downlink_still_works_while_transmit_is_disabled() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));

    assert!(send_cmd(&mut task, &bus, 11, RadioOp::SetTransmit(false)));

    radio.borrow_mut().inject(&lora(&[4, 5, 6]));
    assert!(poll_once(task.as_mut()).is_pending());
    let packet: Packet = bus.downlink.try_receive().unwrap();
    assert_eq!(&packet.bytes[..packet.len], &[4, 5, 6]);
}

#[test]
fn re_enabling_transmit_resumes_sends_and_clears_drop_throttle() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));

    assert!(send_cmd(&mut task, &bus, 12, RadioOp::SetTransmit(false)));
    for _ in 0..3 {
        queue_frame(&bus);
        assert!(poll_once(task.as_mut()).is_pending());
    }
    drain_reports(&bus);

    assert!(send_cmd(&mut task, &bus, 13, RadioOp::SetTransmit(true)));
    let enable_reports = drain_reports(&bus);
    assert!(enable_reports.contains(&Report::Event(Event::TransmitEnabled)));
    assert!(
        enable_reports.contains(&Report::Telemetry(Telemetry::TransmitState(
            TransmitState::Enabled
        )))
    );

    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(calls(&radio).iter().any(|c| matches!(c, Call::Send(7))));
    let send_reports = drain_reports(&bus);
    assert!(send_reports.contains(&Report::Telemetry(Telemetry::BytesSent(7))));

    assert!(send_cmd(&mut task, &bus, 14, RadioOp::SetTransmit(false)));
    drain_reports(&bus);

    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());
    let reports = drain_reports(&bus);
    assert!(reports.contains(&Report::Event(Event::TransmitDropped { dropped: 4 })));
}

#[test]
fn an_expired_transmit_command_is_refused_and_leaves_tx_enabled() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    MockDriver::get().advance(Duration::from_millis(1));
    send_request(&bus, 15, RadioOp::SetTransmit(false), 0);
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((15, false)));

    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(calls(&radio).iter().any(|c| matches!(c, Call::Send(7))));
}

#[test]
fn transmit_disable_preempts_queued_uplink_frames() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());

    // Queue 4 frames AND a TRANSMIT(DISABLED) command before polling.
    for _ in 0..4 {
        queue_frame(&bus);
    }
    assert!(send_cmd(&mut task, &bus, 16, RadioOp::SetTransmit(false)));

    assert_eq!(radio.borrow().sent_count(), 0);
    assert_eq!(bus.uplink.len(), 0);
    assert_eq!(bus.pool.lock(|pool| pool.borrow().in_use()), 0);
}
