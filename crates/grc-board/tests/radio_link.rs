//! Link configuration, downlink delivery, and retune/SF rollback tests.

mod common;

use common::{
    Shared, SlowRetune, allocation_failures, calls, lora, queue_frame, run_shared, run_shared_from,
    send_request, serial, settle,
};
use core::cell::RefCell;
use core::pin::pin;
use embassy_futures::poll_once;
use embassy_time::{Duration, MockDriver};
use grc_board::bus::{Bus, Packet};
use grc_board::radio_task::run;
use grc_radio::fake::{Call, FakeRadio};
use grc_stick::config::{BOOT_FREQUENCY_HZ, BOOT_SPREADING_FACTOR, RX_REARM_DELAY_MS};
use grc_stick::control::RadioOp;

#[test]
fn a_retune_is_answered_with_the_commands_own_sequence_number() {
    let _clock = serial();
    let bus = Bus::new();
    send_request(&bus, 7, RadioOp::SetFreq(437_000_000), u64::MAX);
    settle(FakeRadio::new(), &bus);
    assert_eq!(bus.radio_reply.try_take(), Some((7, true)));
}

fn after_set_spreading_factor_7(fail_to: Option<u8>) -> (RefCell<FakeRadio>, Bus) {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_set_spreading_factor_to = fail_to;
    let radio = RefCell::new(fake);
    send_request(&bus, 5, RadioOp::SetSpreadingFactor(7), u64::MAX);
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
    assert_eq!(
        allocation_failures(&bus),
        grc_stick::config::EVENT_THROTTLE.into()
    );
}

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

fn retune_the_sender_gave_up_on() -> (RefCell<FakeRadio>, Bus) {
    let bus = Bus::new();
    let radio = RefCell::new(FakeRadio::new());
    MockDriver::get().advance(Duration::from_millis(1));
    send_request(&bus, 3, RadioOp::SetFreq(437_000_000), 0);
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

fn late_retune(boot_hz: u32, fail_restore: bool, polls: u32) -> (RefCell<FakeRadio>, Bus) {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    if fail_restore {
        fake.fail_set_frequency_to = Some(boot_hz);
    }
    let radio = RefCell::new(fake);
    let _slow = SlowRetune::of(2_000);
    send_request(
        &bus,
        4,
        RadioOp::SetFreq(437_000_000),
        embassy_time::Instant::now().as_millis() + 1_000,
    );
    run_shared_from(&radio, &bus, polls, RX_REARM_DELAY_MS, boot_hz);
    (radio, bus)
}

fn set_frequencies(radio: &RefCell<FakeRadio>) -> Vec<u32> {
    calls(radio)
        .into_iter()
        .filter_map(|c| match c {
            Call::SetFrequency(hz) => Some(hz),
            _ => None,
        })
        .collect()
}

fn set_frequency_calls(radio: &RefCell<FakeRadio>, hz: u32) -> usize {
    calls(radio)
        .into_iter()
        .filter(|c| *c == Call::SetFrequency(hz))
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
    assert_eq!(set_frequencies(&radio), [437_000_000, BOOT_FREQUENCY_HZ]);
}

#[test]
fn a_restore_that_fails_is_tried_again_before_rx_restarts() {
    let _clock = serial();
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

fn frame_after_a_failed_restore(second_restore_fails: bool) -> Vec<Call> {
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
    if second_restore_fails {
        radio.borrow_mut().fail_set_frequency_to = Some(BOOT_FREQUENCY_HZ);
    }
    queue_frame(&bus);
    assert!(poll_once(task.as_mut()).is_pending());
    calls(&radio)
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
    let tail: Vec<Call> = calls.iter().rev().take(3).rev().copied().collect();
    assert_eq!(
        tail,
        [
            Call::SetFrequency(BOOT_FREQUENCY_HZ),
            Call::SetFrequency(BOOT_FREQUENCY_HZ),
            Call::Send(7)
        ]
    );
}
