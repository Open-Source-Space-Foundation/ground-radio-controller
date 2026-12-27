//! Shared test double and helpers for `radio_task` integration tests.
#![allow(dead_code)]
// Clippy's `allow-*-in-tests` only covers `#[test]` / `#[cfg(test)]` items, not
// helper modules shared across integration test binaries.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use core::cell::{Cell, RefCell};
use core::future::poll_fn;
use core::pin::{Pin, pin};
use core::task::Poll;
use embassy_futures::poll_once;
use embassy_time::{Duration, MockDriver};
use futures_executor::block_on;
use grc_board::bus::{Bus, RadioRequest};
use grc_board::radio_task::run;
use grc_fprime::Event;
use grc_radio::fake::{Call, Failure, FakeRadio};
use grc_radio::{Radio, RxMeta};
use grc_stick::config::BOOT_FREQUENCY_HZ;
use grc_stick::control::{RadioOp, Report};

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

pub(crate) fn lora(body: &[u8]) -> Vec<u8> {
    [&[0_u8; 4][..], body].concat()
}

pub(crate) fn settle(radio: FakeRadio, bus: &Bus) {
    let mut task = pin!(run(radio, bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());
}

pub(crate) fn calls(radio: &RefCell<FakeRadio>) -> Vec<Call> {
    radio.borrow().calls.iter().flatten().copied().collect()
}

pub(crate) fn drain_reports(bus: &Bus) -> Vec<Report> {
    core::iter::from_fn(|| bus.reports.try_receive().ok()).collect()
}

pub(crate) fn count(bus: &Bus, wanted: fn(&Report) -> bool) -> usize {
    drain_reports(bus).into_iter().filter(wanted).count()
}

pub(crate) fn allocation_failures(bus: &Bus) -> usize {
    count(bus, |r| {
        matches!(r, Report::Event(Event::AllocationFailed { .. }))
    })
}

pub(crate) fn queue_frame(bus: &Bus) {
    let handle = bus
        .pool
        .lock(|pool| pool.borrow_mut().store(&[1, 2, 3]))
        .unwrap();
    block_on(bus.uplink.send(handle));
}

pub(crate) fn send_request(bus: &Bus, seq: u32, op: RadioOp, deadline_ms: u64) {
    block_on(bus.radio_command.send(RadioRequest {
        seq,
        deadline_ms,
        op,
    }));
}

pub(crate) fn send_cmd<F: core::future::Future>(
    task: &mut Pin<&mut F>,
    bus: &Bus,
    seq: u32,
    op: RadioOp,
) -> bool {
    send_request(bus, seq, op, u64::MAX);
    assert!(poll_once(task.as_mut()).is_pending());
    let (reply_seq, ok) = bus.radio_reply.try_take().expect("expected radio reply");
    assert_eq!(reply_seq, seq);
    ok
}

pub(crate) fn serial() -> std::sync::MutexGuard<'static, ()> {
    static CLOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    CLOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

thread_local! {
    static RETUNE_MS: Cell<u64> = const { Cell::new(0) };
    static START_CW_MS: Cell<u64> = const { Cell::new(0) };
}

pub(crate) struct SlowRetune;

impl SlowRetune {
    pub(crate) fn of(ms: u64) -> Self {
        RETUNE_MS.set(ms);
        Self
    }
}

impl Drop for SlowRetune {
    fn drop(&mut self) {
        RETUNE_MS.set(0);
    }
}

pub(crate) struct SlowStartCw;

impl SlowStartCw {
    pub(crate) fn of(ms: u64) -> Self {
        START_CW_MS.set(ms);
        Self
    }
}

impl Drop for SlowStartCw {
    fn drop(&mut self) {
        START_CW_MS.set(0);
    }
}

pub(crate) struct Shared<'a>(pub(crate) &'a RefCell<FakeRadio>);

// The fake completes every call except `irq` without suspending, so no borrow
// outlives a poll: the lint cannot see that.
#[allow(clippy::await_holding_refcell_ref)]
impl Radio for Shared<'_> {
    type Error = Failure;

    async fn init(&mut self) -> Result<(), Failure> {
        self.0.borrow_mut().init().await
    }

    async fn send(&mut self, payload: &[u8]) -> Result<(), Failure> {
        if core::mem::take(&mut self.0.borrow_mut().hang_send) {
            core::future::pending::<()>().await;
        }
        self.0.borrow_mut().send(payload).await
    }

    async fn set_frequency(&mut self, hz: u32) -> Result<(), Failure> {
        MockDriver::get().advance(Duration::from_millis(RETUNE_MS.get()));
        self.0.borrow_mut().set_frequency(hz).await
    }

    async fn set_spreading_factor(&mut self, sf: u8) -> Result<(), Failure> {
        self.0.borrow_mut().set_spreading_factor(sf).await
    }

    fn tx_power_dbm(&self) -> i8 {
        self.0.borrow().tx_power_dbm()
    }

    async fn set_tx_power(&mut self, dbm: i8) -> Result<(), Failure> {
        self.0.borrow_mut().set_tx_power(dbm).await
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

    async fn start_cw(&mut self) -> Result<(), Failure> {
        MockDriver::get().advance(Duration::from_millis(START_CW_MS.get()));
        self.0.borrow_mut().start_cw().await
    }

    async fn stop_cw(&mut self) -> Result<(), Failure> {
        self.0.borrow_mut().stop_cw().await
    }
}

pub(crate) fn run_shared(radio: &RefCell<FakeRadio>, bus: &Bus, polls: u32, step_ms: u64) {
    run_shared_from(radio, bus, polls, step_ms, BOOT_FREQUENCY_HZ);
}

pub(crate) fn run_shared_from(
    radio: &RefCell<FakeRadio>,
    bus: &Bus,
    polls: u32,
    step_ms: u64,
    boot_hz: u32,
) {
    let mut task = pin!(run(Shared(radio), bus, boot_hz));
    for _ in 0..polls {
        assert!(poll_once(task.as_mut()).is_pending());
        MockDriver::get().advance(Duration::from_millis(step_ms));
    }
}
