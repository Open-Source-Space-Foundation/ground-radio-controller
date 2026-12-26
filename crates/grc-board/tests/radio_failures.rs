//! Radio init, TX failure, timeout recovery, and RX read-error tests.

mod common;

use common::{
    Shared, SlowRetune, calls, count, drain_reports, lora, queue_frame, run_shared, send_request,
    serial,
};
use core::cell::RefCell;
use core::pin::pin;
use embassy_futures::poll_once;
use embassy_time::{Duration, MockDriver};
use grc_board::bus::Bus;
use grc_board::radio_task::run;
use grc_fprime::{Event, LoRaMode, SendFailureCause, Telemetry};
use grc_radio::RadioErrorKind;
use grc_radio::fake::{Call, FakeRadio};
use grc_stick::config::{
    BOOT_FREQUENCY_HZ, RADIO_INIT_ATTEMPTS, RADIO_INIT_RETRY_MS, RX_REARM_DELAY_MS,
    RX_REARM_RETRIES,
};
use grc_stick::control::{RadioOp, Report};

fn after_a_failed_send() -> Vec<Report> {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_send_kind = Some(RadioErrorKind::Chip);
    let radio = RefCell::new(fake);
    queue_frame(&bus);
    run_shared(&radio, &bus, 1, 0);
    drain_reports(&bus)
}

#[test]
fn a_failed_send_is_counted() {
    let _clock = serial();
    let counted = after_a_failed_send()
        .iter()
        .any(|r| matches!(r, Report::Telemetry(Telemetry::SendFailures(1))));
    assert!(counted);
}

#[test]
fn a_failed_send_is_reported_as_an_event() {
    let _clock = serial();
    let events = after_a_failed_send()
        .iter()
        .filter(|r| matches!(r, Report::Event(Event::SendFailed { .. })))
        .count();
    assert_eq!(events, 1);
}

#[test]
fn a_send_that_works_lets_the_next_failure_be_reported() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    for fail in [true, true, false, true] {
        radio.borrow_mut().fail_send_kind = fail.then_some(RadioErrorKind::Chip);
        queue_frame(&bus);
        assert!(poll_once(task.as_mut()).is_pending());
        MockDriver::get().advance(Duration::from_millis(RX_REARM_DELAY_MS));
        assert!(poll_once(task.as_mut()).is_pending());
    }
    let failed = |r: &Report| matches!(r, Report::Event(Event::SendFailed { .. }));
    assert_eq!(count(&bus, failed), 3);
}

fn frame_for_a_radio_that_never_starts() -> Bus {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_init = RADIO_INIT_ATTEMPTS;
    let radio = RefCell::new(fake);
    queue_frame(&bus);
    run_shared(
        &radio,
        &bus,
        u32::from(RADIO_INIT_ATTEMPTS) + 1,
        RADIO_INIT_RETRY_MS,
    );
    bus
}

#[test]
fn a_radio_that_never_starts_refuses_frames() {
    let _clock = serial();
    let bus = frame_for_a_radio_that_never_starts();
    let refused = |r: &Report| {
        matches!(
            r,
            Report::Event(Event::ConfigurationFailed {
                mode: LoRaMode::Transmit
            })
        )
    };
    assert_eq!(count(&bus, refused), 1);
}

#[test]
fn a_radio_that_never_starts_frees_the_buffers_of_its_frames() {
    let _clock = serial();
    let bus = frame_for_a_radio_that_never_starts();
    assert_eq!(bus.pool.lock(|pool| pool.borrow().in_use()), 0);
}

#[test]
#[should_panic(expected = "radio did not restart RX")]
fn a_radio_that_cannot_restart_receiving_resets_the_stick() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());
    radio.borrow_mut().fail_send_kind = Some(RadioErrorKind::Chip);
    radio.borrow_mut().fail_start_rx = u8::MAX;
    queue_frame(&bus);
    for _ in 0..=u32::from(RX_REARM_RETRIES) + 2 {
        assert!(poll_once(task.as_mut()).is_pending());
        MockDriver::get().advance(Duration::from_millis(RX_REARM_DELAY_MS));
    }
}

fn after_a_failed_read() -> (RefCell<FakeRadio>, Vec<Report>) {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_read = true;
    fake.inject(&lora(&[1]));
    let radio = RefCell::new(fake);
    run_shared(&radio, &bus, 2, RX_REARM_DELAY_MS);
    let reports = drain_reports(&bus);
    (radio, reports)
}

#[test]
fn a_packet_read_that_fails_is_reported() {
    let _clock = serial();
    let (_radio, reports) = after_a_failed_read();
    let reported = reports.iter().any(|r| {
        matches!(
            r,
            Report::Event(Event::ConfigurationFailed {
                mode: LoRaMode::Receive
            })
        )
    });
    assert!(reported);
}

#[test]
fn a_packet_read_that_fails_restarts_rx() {
    let _clock = serial();
    let (radio, _reports) = after_a_failed_read();
    let starts = calls(&radio)
        .into_iter()
        .filter(|c| *c == Call::StartRx)
        .count();
    assert_eq!(starts, 2, "the start-up one and the restart");
}

#[test]
fn send_failure_reports_each_driver_error_kind_and_recovers() {
    let _clock = serial();
    for (kind, expected) in [
        (RadioErrorKind::Spi, SendFailureCause::SpiError),
        (RadioErrorKind::Pin, SendFailureCause::PinError),
        (RadioErrorKind::Busy, SendFailureCause::RadioBusy),
        (RadioErrorKind::Chip, SendFailureCause::ChipError),
        (RadioErrorKind::Unsupported, SendFailureCause::Unsupported),
    ] {
        let bus = Bus::new();
        let radio = RefCell::new(FakeRadio::new());
        let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
        assert!(poll_once(task.as_mut()).is_pending());

        radio.borrow_mut().fail_send_kind = Some(kind);
        queue_frame(&bus);
        assert!(poll_once(task.as_mut()).is_pending());
        let reports = drain_reports(&bus);
        assert!(
            reports.contains(&Report::Event(Event::SendFailed { status: expected })),
            "expected {expected:?} for {kind:?}, got {reports:?}"
        );

        MockDriver::get().advance(Duration::from_millis(RX_REARM_DELAY_MS));
        assert!(poll_once(task.as_mut()).is_pending());
        queue_frame(&bus);
        assert!(poll_once(task.as_mut()).is_pending());
        assert_eq!(radio.borrow().sent_count(), 1);
    }
}

#[test]
fn a_hung_send_reports_tx_timeout_and_recovers_on_next_frame() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());

    radio.borrow_mut().hang_send = true;
    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());

    MockDriver::get().advance(Duration::from_secs(5));
    assert!(poll_once(task.as_mut()).is_pending());
    let reports = drain_reports(&bus);
    assert!(reports.contains(&Report::Event(Event::SendFailed {
        status: SendFailureCause::TxTimeout,
    })));
    assert!(reports.contains(&Report::Telemetry(Telemetry::SendFailures(1))));

    MockDriver::get().advance(Duration::from_millis(RX_REARM_DELAY_MS));
    assert!(poll_once(task.as_mut()).is_pending());
    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(radio.borrow().sent_count(), 1);
}

#[test]
fn a_hung_send_stands_the_radio_by_as_soon_as_it_times_out() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());

    radio.borrow_mut().hang_send = true;
    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());

    MockDriver::get().advance(Duration::from_secs(5));
    assert!(poll_once(task.as_mut()).is_pending());
    // The hung send never reaches the fake, so it logs no `Send`.
    let calls: Vec<Call> = radio.borrow().calls.iter().flatten().copied().collect();
    assert_eq!(calls, [Call::Init, Call::StartRx, Call::StopCw]);
}

#[test]
fn a_frame_dropped_on_unsettled_carrier_reports_carrier_unsettled() {
    let _clock = serial();
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_set_frequency_to = Some(BOOT_FREQUENCY_HZ);
    let radio = RefCell::new(fake);
    let _slow = SlowRetune::of(2_000);
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    send_request(
        &bus,
        4,
        RadioOp::SetFreq(437_000_000),
        embassy_time::Instant::now().as_millis() + 1_000,
    );
    assert!(poll_once(task.as_mut()).is_pending());
    radio.borrow_mut().fail_set_frequency_to = Some(BOOT_FREQUENCY_HZ);
    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());
    let reports = drain_reports(&bus);
    assert!(reports.contains(&Report::Event(Event::SendFailed {
        status: SendFailureCause::CarrierUnsettled,
    })));
}

#[test]
fn a_radio_reset_by_a_failed_standby_is_initialised_again_and_listens() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());
    radio.borrow_mut().lost_config = true;
    queue_frame(&bus);
    for _ in 0..3 {
        assert!(poll_once(task.as_mut()).is_pending());
        MockDriver::get().advance(Duration::from_millis(RX_REARM_DELAY_MS));
    }
    assert!(!radio.borrow().lost_config);
    assert_eq!(
        calls(&radio)[2..],
        [Call::Send(4 + 3), Call::StartRx, Call::Init, Call::StartRx]
    );
}
