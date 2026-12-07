//! The radio task against the fake radio, on the host. It never waits on
//! hardware: each test queues what it needs, polls the task until it has
//! nothing left to do, and reads the bus.

use core::cell::RefCell;
use core::future::poll_fn;
use core::pin::pin;
use core::task::Poll;
use embassy_futures::poll_once;
use futures_executor::block_on;
use grc_board::bus::{Bus, Packet, RadioCommand};
use grc_board::radio_task::run;
use grc_fprime::Event;
use grc_radio::fake::{Failure, FakeRadio};
use grc_radio::{Radio, RxMeta};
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

    async fn set_frequency(&mut self, hz: u32) -> Result<(), Failure> {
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
