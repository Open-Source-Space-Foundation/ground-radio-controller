//! The radio task against the fake radio, on the host. It never waits on
//! hardware: each test queues what it needs, polls the task until it has
//! nothing left to do, and reads the bus.

use core::cell::RefCell;
use core::future::poll_fn;
use core::pin::pin;
use core::task::Poll;
use embassy_futures::poll_once;
use embassy_time::{Duration, MockDriver};
use futures_executor::block_on;
use grc_board::bus::{Bus, Packet, RadioCommand};
use grc_board::radio_task::run;
use grc_fprime::{
    ContinuousWaveRejectReason, ContinuousWaveState, Event, LoRaMode, SendFailureCause, Telemetry,
    TransmitState,
};
use grc_radio::fake::{Call, Failure, FakeRadio};
use grc_radio::{Radio, RadioErrorKind, RxMeta};
use grc_stick::config::{
    BOOT_FREQUENCY_HZ, BOOT_SPREADING_FACTOR, MAX_CW_DURATION_S, RADIO_INIT_ATTEMPTS,
    RADIO_INIT_RETRY_MS, RX_REARM_DELAY_MS, RX_REARM_RETRIES,
};
use grc_stick::control::Report;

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

/// A LoRa payload of `body` behind the 4-byte link header.
fn lora(body: &[u8]) -> Vec<u8> {
    [&[0_u8; 4][..], body].concat()
}

/// Polls the radio task until it waits on something that is not there.
fn settle(radio: FakeRadio, bus: &Bus) {
    let mut task = pin!(run(radio, bus, BOOT_FREQUENCY_HZ));
    // The task never returns; one poll runs it through everything ready.
    assert!(poll_once(task.as_mut()).is_pending());
}

fn allocation_failures(bus: &Bus) -> usize {
    core::iter::from_fn(|| bus.reports.try_receive().ok())
        .filter(|r| matches!(r, Report::Event(Event::AllocationFailed { .. })))
        .count()
}

#[test]
fn a_retune_is_answered_with_the_commands_own_sequence_number() {
    let _clock = serial();
    let bus = Bus::new();
    block_on(bus.radio_command.send(RadioCommand::SetFrequency {
        seq: 7,
        hz: 437_000_000,
        deadline_ms: u64::MAX,
    }));
    settle(FakeRadio::new(), &bus);
    assert_eq!(bus.radio_reply.try_take(), Some((7, true)));
}

/// The fake's calls, in order, without the empty slots.
fn calls(radio: &RefCell<FakeRadio>) -> Vec<Call> {
    radio.borrow().calls.iter().flatten().copied().collect()
}

/// The radio task over a fake that fails `fail_to` once, after one
/// `SET_SPREADING_FACTOR` to 7.
fn after_set_spreading_factor_7(fail_to: Option<u8>) -> (RefCell<FakeRadio>, Bus) {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_set_spreading_factor_to = fail_to;
    let radio = RefCell::new(fake);
    block_on(bus.radio_command.send(RadioCommand::SetSpreadingFactor {
        seq: 5,
        sf: 7,
        deadline_ms: u64::MAX,
    }));
    run_shared(&radio, &bus, 1, 0);
    (radio, bus)
}

#[test]
fn a_new_spreading_factor_is_set_and_reception_restarts() {
    let _clock = serial();
    let (radio, _bus) = after_set_spreading_factor_7(None);
    assert_eq!(
        calls(&radio),
        [
            Call::Init,
            Call::StartRx,
            Call::SetSpreadingFactor(7),
            Call::StartRx
        ]
    );
}

#[test]
fn a_new_spreading_factor_is_answered_with_the_commands_own_sequence_number() {
    let _clock = serial();
    let (_radio, bus) = after_set_spreading_factor_7(None);
    assert_eq!(bus.radio_reply.try_take(), Some((5, true)));
}

#[test]
fn a_spreading_factor_that_failed_goes_back_to_the_boot_one() {
    let _clock = serial();
    let (radio, _bus) = after_set_spreading_factor_7(Some(7));
    assert_eq!(
        calls(&radio),
        [
            Call::Init,
            Call::StartRx,
            Call::SetSpreadingFactor(7),
            Call::SetSpreadingFactor(BOOT_SPREADING_FACTOR),
            Call::StartRx
        ]
    );
}

#[test]
fn a_spreading_factor_that_failed_is_answered_as_failed() {
    let _clock = serial();
    let (_radio, bus) = after_set_spreading_factor_7(Some(7));
    assert_eq!(bus.radio_reply.try_take(), Some((5, false)));
}

#[test]
fn a_received_packet_reaches_the_downlink_without_its_header() {
    let _clock = serial();
    let bus = Bus::new();
    let mut radio = FakeRadio::new();
    radio.inject(&lora(&[1, 2, 3]));
    settle(radio, &bus);
    let packet: Packet = bus.downlink.try_receive().unwrap();
    assert_eq!(&packet.bytes[..packet.len], &[1, 2, 3]);
}

#[test]
fn a_host_that_stops_reading_gets_one_event_per_throttle_not_one_per_packet() {
    let _clock = serial();
    let bus = Bus::new();
    let mut radio = FakeRadio::new();
    for _ in 0..6 {
        radio.inject(&lora(&[9]));
    }
    settle(radio, &bus);
    // Two fit the downlink; the other four are dropped.
    assert_eq!(
        allocation_failures(&bus),
        grc_stick::config::EVENT_THROTTLE.into()
    );
}

/// The mock clock is shared by every test thread, and these tests move it, so
/// they run one at a time. (A panicking test poisons the lock: the next one
/// goes on, as the clock holds no state that matters.)
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static CLOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    CLOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

thread_local! {
    /// How long a retune takes on this test's thread. The mock clock is shared
    /// by every thread, so a test that needs a late retune sets this rather
    /// than relying on a short deadline.
    static RETUNE_MS: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
}

/// The task owns its radio, so a test that feeds it mid-run shares the fake.
struct Shared<'a>(&'a RefCell<FakeRadio>);

// The fake completes every call except `irq` without suspending, so no borrow
// outlives a poll: the lint cannot see that.
#[allow(clippy::await_holding_refcell_ref)]
impl Radio for Shared<'_> {
    type Error = Failure;

    async fn init(&mut self) -> Result<(), Failure> {
        self.0.borrow_mut().init().await
    }

    async fn send(&mut self, payload: &[u8]) -> Result<(), Failure> {
        let hang = {
            let mut radio = self.0.borrow_mut();
            if core::mem::take(&mut radio.hang_send) {
                true
            } else {
                return radio.send(payload).await;
            }
        };
        if hang {
            core::future::pending::<()>().await;
        }
        Ok(())
    }

    async fn set_frequency(&mut self, hz: u32) -> Result<(), Failure> {
        MockDriver::get().advance(Duration::from_millis(RETUNE_MS.get()));
        self.0.borrow_mut().set_frequency(hz).await
    }

    async fn set_spreading_factor(&mut self, sf: u8) -> Result<(), Failure> {
        self.0.borrow_mut().set_spreading_factor(sf).await
    }

    async fn start_rx(&mut self) -> Result<(), Failure> {
        self.0.borrow_mut().start_rx().await
    }

    async fn irq(&mut self) -> Result<(), Failure> {
        poll_fn(|_| {
            if self.0.borrow().queued() > 0 {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        Ok(())
    }

    async fn read_packet(&mut self, buf: &mut [u8]) -> Result<Option<RxMeta>, Failure> {
        self.0.borrow_mut().read_packet(buf).await
    }

    fn supports_cw(&self) -> bool {
        self.0.borrow().supports_cw()
    }

    async fn start_cw(&mut self) -> Result<(), Failure> {
        self.0.borrow_mut().start_cw().await
    }

    async fn stop_cw(&mut self) -> Result<(), Failure> {
        self.0.borrow_mut().stop_cw().await
    }
}

/// Fills the downlink and the throttle, then empties the downlink as the
/// data port would, `delivered` or not, and sends four more packets. Returns
/// the drops reported for those four.
fn drops_after_the_host_reads(delivered: bool) -> usize {
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    for _ in 0..6 {
        radio.borrow_mut().inject(&lora(&[9]));
    }
    assert!(poll_once(task.as_mut()).is_pending());
    allocation_failures(&bus);
    while bus.downlink.try_receive().is_ok() {}
    if delivered {
        bus.delivered.signal(());
    }
    for _ in 0..4 {
        radio.borrow_mut().inject(&lora(&[9]));
    }
    assert!(poll_once(task.as_mut()).is_pending());
    allocation_failures(&bus)
}

#[test]
fn a_delivery_to_the_host_lets_the_next_drops_be_reported() {
    let _clock = serial();
    assert_eq!(
        drops_after_the_host_reads(true),
        grc_stick::config::EVENT_THROTTLE.into()
    );
}

#[test]
fn without_a_delivery_the_drops_stay_silent() {
    let _clock = serial();
    assert_eq!(drops_after_the_host_reads(false), 0);
}

/// Runs the task over a shared fake until it waits on something that is not
/// there, advancing the clock `step_ms` between polls, `polls` times.
fn run_shared(radio: &RefCell<FakeRadio>, bus: &Bus, polls: u32, step_ms: u64) {
    run_shared_from(radio, bus, polls, step_ms, BOOT_FREQUENCY_HZ);
}

/// `run_shared` for a board that booted on `boot_hz`.
fn run_shared_from(radio: &RefCell<FakeRadio>, bus: &Bus, polls: u32, step_ms: u64, boot_hz: u32) {
    let mut task = pin!(run(Shared(radio), bus, boot_hz));
    for _ in 0..polls {
        assert!(poll_once(task.as_mut()).is_pending());
        MockDriver::get().advance(Duration::from_millis(step_ms));
    }
}

fn queue_frame(bus: &Bus) {
    let handle = bus
        .pool
        .lock(|pool| pool.borrow_mut().store(&[1, 2, 3]))
        .unwrap();
    block_on(bus.uplink.send(handle));
}

fn count(bus: &Bus, wanted: fn(&Report) -> bool) -> usize {
    core::iter::from_fn(|| bus.reports.try_receive().ok())
        .filter(wanted)
        .count()
}

/// A retune whose deadline passed before the radio reached it.
fn retune_the_sender_gave_up_on() -> (RefCell<FakeRadio>, Bus) {
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    // The clock is now 1 ms; the deadline was 0.
    MockDriver::get().advance(Duration::from_millis(1));
    block_on(bus.radio_command.send(RadioCommand::SetFrequency {
        seq: 3,
        hz: 437_000_000,
        deadline_ms: 0,
    }));
    run_shared(&radio, &bus, 1, 0);
    (radio, bus)
}

#[test]
fn a_retune_the_sender_gave_up_on_is_refused() {
    let _clock = serial();
    let (_radio, bus) = retune_the_sender_gave_up_on();
    assert_eq!(bus.radio_reply.try_take(), Some((3, false)));
}

#[test]
fn a_retune_the_sender_gave_up_on_never_runs() {
    let _clock = serial();
    let (radio, _bus) = retune_the_sender_gave_up_on();
    assert_eq!(set_frequency_calls(&radio, 437_000_000), 0);
}

/// The reports after one frame whose send fails.
fn after_a_failed_send() -> Vec<Report> {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_send = true;
    let radio = RefCell::new(fake);
    queue_frame(&bus);
    run_shared(&radio, &bus, 1, 0);
    core::iter::from_fn(|| bus.reports.try_receive().ok()).collect()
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
    // Two failures use up the throttle; a third would be silent.
    for fail in [true, true, false, true] {
        radio.borrow_mut().fail_send = fail;
        queue_frame(&bus);
        assert!(poll_once(task.as_mut()).is_pending());
        // A failed send waits out the re-arm delay before the next frame.
        MockDriver::get().advance(Duration::from_millis(RX_REARM_DELAY_MS));
        assert!(poll_once(task.as_mut()).is_pending());
    }
    let failed = |r: &Report| matches!(r, Report::Event(Event::SendFailed { .. }));
    assert_eq!(count(&bus, failed), 3);
}

/// One frame queued for a radio that never starts.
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
    // Start cleanly, then fail the send and every restart after it.
    assert!(poll_once(task.as_mut()).is_pending());
    radio.borrow_mut().fail_send = true;
    radio.borrow_mut().fail_start_rx = u8::MAX;
    queue_frame(&bus);
    // One retry per poll; the budget is spent within a few more.
    for _ in 0..=u32::from(RX_REARM_RETRIES) + 2 {
        assert!(poll_once(task.as_mut()).is_pending());
        MockDriver::get().advance(Duration::from_millis(RX_REARM_DELAY_MS));
    }
}

/// Makes every retune on this thread take `ms`, until it is dropped, so a
/// test cannot leave the setting behind for the one that runs next.
struct SlowRetune;

impl SlowRetune {
    fn of(ms: u64) -> Self {
        RETUNE_MS.set(ms);
        Self
    }
}

impl Drop for SlowRetune {
    fn drop(&mut self) {
        RETUNE_MS.set(0);
    }
}

/// A retune to 437 MHz that ends after its deadline, run on a fake that
/// fails the first `set_frequency` back to the boot carrier if `fail_restore`.
/// Returns the radio and the bus after the task has run for `polls` polls.
fn late_retune(boot_hz: u32, fail_restore: bool, polls: u32) -> (RefCell<FakeRadio>, Bus) {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    if fail_restore {
        fake.fail_set_frequency_to = Some(boot_hz);
    }
    let radio = RefCell::new(fake);
    // The retune takes 2 s and the deadline is 1 s out: it ends late.
    let _slow = SlowRetune::of(2_000);
    block_on(bus.radio_command.send(RadioCommand::SetFrequency {
        seq: 4,
        hz: 437_000_000,
        deadline_ms: embassy_time::Instant::now().as_millis() + 1_000,
    }));
    run_shared_from(&radio, &bus, polls, RX_REARM_DELAY_MS, boot_hz);
    (radio, bus)
}

/// The carriers the radio was tuned to, in order.
fn set_frequencies(radio: &RefCell<FakeRadio>) -> Vec<u32> {
    radio
        .borrow()
        .calls
        .iter()
        .filter_map(|c| match c {
            Some(Call::SetFrequency(hz)) => Some(*hz),
            _ => None,
        })
        .collect()
}

fn set_frequency_calls(radio: &RefCell<FakeRadio>, hz: u32) -> usize {
    radio
        .borrow()
        .calls
        .iter()
        .filter(|c| **c == Some(Call::SetFrequency(hz)))
        .count()
}

#[test]
fn a_retune_that_ends_after_its_deadline_is_reported_as_failed() {
    let _clock = serial();
    let (_radio, bus) = late_retune(BOOT_FREQUENCY_HZ, false, 1);
    assert_eq!(bus.radio_reply.try_take(), Some((4, false)));
}

#[test]
fn a_retune_that_ends_after_its_deadline_is_put_back_on_the_boot_carrier() {
    let _clock = serial();
    let (radio, _bus) = late_retune(BOOT_FREQUENCY_HZ, false, 1);
    // It ran (so this is not the early refusal) and was undone.
    assert_eq!(set_frequencies(&radio), [437_000_000, BOOT_FREQUENCY_HZ]);
}

#[test]
fn a_restore_that_fails_is_tried_again_before_rx_restarts() {
    let _clock = serial();
    // The first poll runs the retune and the failed restore; the second, after
    // the re-arm delay, tunes back and starts RX.
    let (radio, _bus) = late_retune(BOOT_FREQUENCY_HZ, true, 2);
    assert_eq!(set_frequency_calls(&radio, BOOT_FREQUENCY_HZ), 2);
}

#[test]
fn a_failed_retune_goes_back_to_the_frequency_the_board_booted_on() {
    let _clock = serial();
    let boot_hz = 440_000_000;
    let (radio, _bus) = late_retune(boot_hz, false, 1);
    assert_eq!(set_frequencies(&radio), [437_000_000, boot_hz]);
}

/// A retune that ends late and is not put back, then a frame to send. The
/// frame's own tune to the boot carrier fails too if `second_restore_fails`.
fn frame_after_a_failed_restore(second_restore_fails: bool) -> Vec<Call> {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_set_frequency_to = Some(BOOT_FREQUENCY_HZ);
    let radio = RefCell::new(fake);
    let _slow = SlowRetune::of(2_000);
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    block_on(bus.radio_command.send(RadioCommand::SetFrequency {
        seq: 4,
        hz: 437_000_000,
        deadline_ms: embassy_time::Instant::now().as_millis() + 1_000,
    }));
    // The retune ends late and the carrier is not put back.
    assert!(poll_once(task.as_mut()).is_pending());
    if second_restore_fails {
        radio.borrow_mut().fail_set_frequency_to = Some(BOOT_FREQUENCY_HZ);
    }
    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());
    radio.borrow().calls.iter().flatten().copied().collect()
}

#[test]
fn a_frame_is_not_sent_while_the_carrier_is_still_the_refused_one() {
    let _clock = serial();
    let calls = frame_after_a_failed_restore(true);
    assert!(!calls.iter().any(|c| matches!(c, Call::Send(_))));
}

#[test]
fn a_frame_is_sent_after_a_second_try_at_the_carrier() {
    let _clock = serial();
    let calls = frame_after_a_failed_restore(false);
    // The failed restore, then the frame's own tune, then the send.
    let tail: Vec<Call> = calls.iter().rev().take(3).rev().copied().collect();
    // The 3 bytes of the frame behind the 4-byte link header.
    assert_eq!(
        tail,
        [
            Call::SetFrequency(BOOT_FREQUENCY_HZ),
            Call::SetFrequency(BOOT_FREQUENCY_HZ),
            Call::Send(7)
        ]
    );
}

/// The reports after a packet whose read fails and the re-arm that follows.
fn after_a_failed_read() -> (RefCell<FakeRadio>, Vec<Report>) {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_read = true;
    fake.inject(&lora(&[1]));
    let radio = RefCell::new(fake);
    run_shared(&radio, &bus, 2, RX_REARM_DELAY_MS);
    let reports = core::iter::from_fn(|| bus.reports.try_receive().ok()).collect();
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
    let starts = radio
        .borrow()
        .calls
        .iter()
        .filter(|c| **c == Some(Call::StartRx))
        .count();
    assert_eq!(starts, 2, "the start-up one and the restart");
}

fn drain_reports(bus: &Bus) -> Vec<Report> {
    core::iter::from_fn(|| bus.reports.try_receive().ok()).collect()
}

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

    block_on(bus.radio_command.send(RadioCommand::SetTransmit {
        seq: 10,
        enabled: false,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((10, true)));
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

    block_on(bus.radio_command.send(RadioCommand::SetTransmit {
        seq: 11,
        enabled: false,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((11, true)));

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

    block_on(bus.radio_command.send(RadioCommand::SetTransmit {
        seq: 12,
        enabled: false,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((12, true)));

    for _ in 0..3 {
        queue_frame(&bus);
        assert!(poll_once(task.as_mut()).is_pending());
    }
    drain_reports(&bus);

    block_on(bus.radio_command.send(RadioCommand::SetTransmit {
        seq: 13,
        enabled: true,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((13, true)));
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

    // Disabling again after re-enabling reports drops again because the throttle was cleared.
    block_on(bus.radio_command.send(RadioCommand::SetTransmit {
        seq: 14,
        enabled: false,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((14, true)));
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
    block_on(bus.radio_command.send(RadioCommand::SetTransmit {
        seq: 15,
        enabled: false,
        deadline_ms: 0,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((15, false)));

    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(calls(&radio).iter().any(|c| matches!(c, Call::Send(7))));
}

#[test]
fn continuous_wave_is_rejected_when_transmit_is_disabled_and_stopped_by_tx_disable() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());

    block_on(bus.radio_command.send(RadioCommand::SetTransmit {
        seq: 30,
        enabled: false,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((30, true)));
    drain_reports(&bus);

    block_on(bus.radio_command.send(RadioCommand::ContinuousWave {
        seq: 31,
        active: true,
        duration_s: 5,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((31, false)));
    assert!(!calls(&radio).contains(&Call::StartCw));
    assert!(
        drain_reports(&bus).contains(&Report::Event(Event::ContinuousWaveRejected {
            reason: ContinuousWaveRejectReason::TransmitDisabled,
        }))
    );

    block_on(bus.radio_command.send(RadioCommand::SetTransmit {
        seq: 32,
        enabled: true,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((32, true)));

    block_on(bus.radio_command.send(RadioCommand::ContinuousWave {
        seq: 33,
        active: true,
        duration_s: 5,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((33, true)));
    drain_reports(&bus);

    block_on(bus.radio_command.send(RadioCommand::SetTransmit {
        seq: 34,
        enabled: false,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((34, true)));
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
        let reports: Vec<Report> = core::iter::from_fn(|| bus.reports.try_receive().ok()).collect();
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

    // Advance past the 4-second TX_TIMEOUT.
    MockDriver::get().advance(Duration::from_secs(5));
    assert!(poll_once(task.as_mut()).is_pending());
    let reports: Vec<Report> = core::iter::from_fn(|| bus.reports.try_receive().ok()).collect();
    assert!(reports.contains(&Report::Event(Event::SendFailed {
        status: SendFailureCause::TxTimeout,
    })));
    assert!(reports.contains(&Report::Telemetry(Telemetry::SendFailures(1))));

    // After re-arm delay, the next frame transmits cleanly.
    MockDriver::get().advance(Duration::from_millis(RX_REARM_DELAY_MS));
    assert!(poll_once(task.as_mut()).is_pending());
    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(radio.borrow().sent_count(), 1);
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
    block_on(bus.radio_command.send(RadioCommand::SetFrequency {
        seq: 4,
        hz: 437_000_000,
        deadline_ms: embassy_time::Instant::now().as_millis() + 1_000,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    radio.borrow_mut().fail_set_frequency_to = Some(BOOT_FREQUENCY_HZ);
    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());
    let reports: Vec<Report> = core::iter::from_fn(|| bus.reports.try_receive().ok()).collect();
    assert!(reports.contains(&Report::Event(Event::SendFailed {
        status: SendFailureCause::CarrierUnsettled,
    })));
}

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

    block_on(bus.radio_command.send(RadioCommand::ContinuousWave {
        seq: 10,
        active: true,
        duration_s: 10,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((10, true)));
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

    block_on(bus.radio_command.send(RadioCommand::ContinuousWave {
        seq: 11,
        active: false,
        duration_s: 0,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((11, true)));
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

    block_on(bus.radio_command.send(RadioCommand::ContinuousWave {
        seq: 20,
        active: true,
        duration_s: 2,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((20, true)));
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

    block_on(bus.radio_command.send(RadioCommand::ContinuousWave {
        seq: 21,
        active: true,
        duration_s: MAX_CW_DURATION_S + 50,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((21, true)));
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
fn continuous_wave_is_rejected_on_unsupported_radio() {
    let _clock = serial();
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.supports_cw = false;
    let radio = RefCell::new(fake);
    block_on(bus.radio_command.send(RadioCommand::ContinuousWave {
        seq: 22,
        active: true,
        duration_s: 5,
        deadline_ms: u64::MAX,
    }));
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
    block_on(bus.radio_command.send(RadioCommand::ContinuousWave {
        seq: 23,
        active: true,
        duration_s: 5,
        deadline_ms: u64::MAX,
    }));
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
fn continuous_wave_holds_uplink_frames_until_carrier_ends() {
    let _clock = serial();
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());

    block_on(bus.radio_command.send(RadioCommand::ContinuousWave {
        seq: 24,
        active: true,
        duration_s: 2,
        deadline_ms: u64::MAX,
    }));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(bus.radio_reply.try_take(), Some((24, true)));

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
fn tx_in_flight_flag_is_set_during_send_and_cleared_after() {
    use core::sync::atomic::Ordering;

    struct YieldingSendRadio {
        yielded: bool,
    }
    impl Radio for YieldingSendRadio {
        type Error = Failure;
        async fn init(&mut self) -> Result<(), Failure> {
            Ok(())
        }
        async fn send(&mut self, _payload: &[u8]) -> Result<(), Failure> {
            let mut done = false;
            poll_fn(|_| {
                if done {
                    Poll::Ready(())
                } else {
                    done = true;
                    self.yielded = true;
                    Poll::Pending
                }
            })
            .await;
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
    queue_frame(&bus);
    let mut task = pin!(run(
        YieldingSendRadio { yielded: false },
        &bus,
        BOOT_FREQUENCY_HZ
    ));
    // First poll starts send() and yields mid-transmission.
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(bus.tx_in_flight.load(Ordering::Acquire));

    // Second poll finishes send() and clears tx_in_flight.
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(!bus.tx_in_flight.load(Ordering::Acquire));
}
