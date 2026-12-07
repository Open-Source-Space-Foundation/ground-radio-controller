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
use grc_fprime::Event;
use grc_fprime::{LoRaMode, Telemetry};
use grc_radio::fake::{Call, Failure, FakeRadio};
use grc_radio::{Radio, RxMeta};
use grc_stick::config::{
    RADIO_INIT_ATTEMPTS, RADIO_INIT_RETRY_MS, RX_REARM_DELAY_MS, RX_REARM_RETRIES,
};
use grc_stick::control::Report;

/// `defmt` needs a logger to link; the tests log nowhere.
#[defmt::global_logger]
struct NoLogger;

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
    let mut task = pin!(run(radio, bus));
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
    let bus = Bus::new();
    block_on(bus.radio_command.send(RadioCommand::SetFrequency {
        seq: 7,
        hz: 437_000_000,
        deadline_ms: u64::MAX,
    }));
    settle(FakeRadio::new(), &bus);
    assert_eq!(bus.radio_reply.try_take(), Some((7, true)));
}

#[test]
fn a_received_packet_reaches_the_downlink_without_its_header() {
    let bus = Bus::new();
    let mut radio = FakeRadio::new();
    radio.inject(&lora(&[1, 2, 3]));
    settle(radio, &bus);
    let packet: Packet = bus.downlink.try_receive().unwrap();
    assert_eq!(&packet.bytes[..packet.len], &[1, 2, 3]);
}

#[test]
fn a_host_that_stops_reading_gets_one_event_per_throttle_not_one_per_packet() {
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
        self.0.borrow_mut().send(payload).await
    }

    fn frequency_hz(&self) -> u32 {
        self.0.borrow().frequency_hz()
    }

    async fn set_frequency(&mut self, hz: u32) -> Result<(), Failure> {
        MockDriver::get().advance(Duration::from_millis(RETUNE_MS.get()));
        self.0.borrow_mut().set_frequency(hz).await
    }

    async fn start_rx(&mut self) -> Result<(), Failure> {
        self.0.borrow_mut().start_rx().await
    }

    async fn irq(&mut self) {
        poll_fn(|_| {
            if self.0.borrow().queued() > 0 {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
    }

    async fn read_packet(&mut self, buf: &mut [u8]) -> Result<Option<RxMeta>, Failure> {
        self.0.borrow_mut().read_packet(buf).await
    }
}

/// Fills the downlink and the throttle, then empties the downlink as the
/// data port would, `delivered` or not, and sends four more packets. Returns
/// the drops reported for those four.
fn drops_after_the_host_reads(delivered: bool) -> usize {
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus));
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
    assert_eq!(
        drops_after_the_host_reads(true),
        grc_stick::config::EVENT_THROTTLE.into()
    );
}

#[test]
fn without_a_delivery_the_drops_stay_silent() {
    assert_eq!(drops_after_the_host_reads(false), 0);
}

/// Runs the task over a shared fake until it waits on something that is not
/// there, advancing the clock `step_ms` between polls, `polls` times.
fn run_shared(radio: &RefCell<FakeRadio>, bus: &Bus, polls: u32, step_ms: u64) {
    let mut task = pin!(run(Shared(radio), bus));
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

#[test]
fn a_retune_the_sender_gave_up_on_is_refused_and_never_runs() {
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    // The sender's deadline passed (the clock is now 1 ms) before the radio
    // reached the command.
    MockDriver::get().advance(Duration::from_millis(1));
    block_on(bus.radio_command.send(RadioCommand::SetFrequency {
        seq: 3,
        hz: 437_000_000,
        deadline_ms: 0,
    }));
    run_shared(&radio, &bus, 1, 0);
    assert_eq!(bus.radio_reply.try_take(), Some((3, false)));
    assert!(
        !radio
            .borrow()
            .calls
            .contains(&Some(Call::SetFrequency(437_000_000)))
    );
}

#[test]
fn a_failed_send_is_counted_and_reported() {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_send = true;
    let radio = RefCell::new(fake);
    queue_frame(&bus);
    run_shared(&radio, &bus, 1, 0);
    let mut failures = 0;
    let mut events = 0;
    while let Ok(report) = bus.reports.try_receive() {
        match report {
            Report::Telemetry(Telemetry::SendFailures(n)) => failures = n,
            Report::Event(Event::SendFailed { .. }) => events += 1,
            _ => {}
        }
    }
    assert_eq!((failures, events), (1, 1));
}

#[test]
fn a_send_that_works_lets_the_next_failure_be_reported() {
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus));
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

#[test]
fn a_radio_that_never_starts_drops_frames_and_frees_their_buffers() {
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
    let refused = |r: &Report| {
        matches!(
            r,
            Report::Event(Event::ConfigurationFailed {
                mode: LoRaMode::Transmit
            })
        )
    };
    assert_eq!(count(&bus, refused), 1);
    assert_eq!(bus.pool.lock(|pool| pool.borrow().in_use()), 0);
}

#[test]
#[should_panic(expected = "radio did not restart RX")]
fn a_radio_that_cannot_restart_receiving_resets_the_stick() {
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    let mut task = pin!(run(Shared(&radio), &bus));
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

#[test]
fn a_retune_that_ends_after_its_deadline_is_put_back() {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.frequency_hz = 433_000_000;
    let radio = RefCell::new(fake);
    // The retune takes 2 s and the deadline is 1 s out: it ends late.
    RETUNE_MS.set(2_000);
    block_on(bus.radio_command.send(RadioCommand::SetFrequency {
        seq: 4,
        hz: 437_000_000,
        deadline_ms: embassy_time::Instant::now().as_millis() + 1_000,
    }));
    run_shared(&radio, &bus, 1, 0);
    assert_eq!(bus.radio_reply.try_take(), Some((4, false)));
    // The retune ran and was undone: the two calls are in the log, so this
    // is not the early refusal.
    let calls = radio.borrow().calls;
    assert!(calls.contains(&Some(Call::SetFrequency(437_000_000))));
    assert!(calls.contains(&Some(Call::SetFrequency(433_000_000))));
}

#[test]
fn a_packet_read_that_fails_is_reported_and_rx_restarts() {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_read = true;
    fake.inject(&lora(&[1]));
    let radio = RefCell::new(fake);
    run_shared(&radio, &bus, 2, RX_REARM_DELAY_MS);
    let starts = radio
        .borrow()
        .calls
        .iter()
        .filter(|c| **c == Some(Call::StartRx))
        .count();
    assert_eq!(starts, 2, "the start-up one and the restart");
    let reported = core::iter::from_fn(|| bus.reports.try_receive().ok()).any(|r| {
        matches!(
            r,
            Report::Event(Event::ConfigurationFailed {
                mode: LoRaMode::Receive
            })
        )
    });
    assert!(reported);
}
