//! What the tasks share: channels, signals and the frame pool.
//!
//! Every producer that must never wait (the radio, the control task) uses
//! `try_send`, and a full channel drops the report: nothing in the stick
//! blocks on the host reading a port.

use core::cell::RefCell;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use grc_stick::config::{DOWNLINK_DEPTH, MAX_LORA_PAYLOAD, UPLINK_QUEUE_DEPTH};
use grc_stick::control::Report;
use grc_stick::pool::{FramePool, Handle};

type Raw = CriticalSectionRawMutex;

/// Reports waiting for the control port's TM downlink.
const REPORTS_DEPTH: usize = 32;

/// A packet received over the radio, header stripped, for the data port.
#[derive(Clone, Copy)]
pub(crate) struct Packet {
    pub(crate) len: usize,
    pub(crate) bytes: [u8; MAX_LORA_PAYLOAD],
}

/// A command for the radio task.
#[derive(Clone, Copy)]
pub(crate) enum RadioCommand {
    SetFrequency(u32),
}

/// Uplink frames, as handles into [`POOL`], waiting for the radio.
pub(crate) static UPLINK: Channel<Raw, Handle, UPLINK_QUEUE_DEPTH> = Channel::new();

/// Frame buffers for the uplink: 16 queued and one in flight.
pub(crate) static POOL: Mutex<Raw, RefCell<FramePool>> = Mutex::new(RefCell::new(FramePool::new()));

/// Raised when a buffer goes back to the pool, so the data port can retry a
/// frame that found none.
pub(crate) static BUFFER_FREED: Signal<Raw, ()> = Signal::new();

/// Events and telemetry for the control port.
pub(crate) static REPORTS: Channel<Raw, Report, REPORTS_DEPTH> = Channel::new();

/// Received packets for the data port.
pub(crate) static DOWNLINK: Channel<Raw, Packet, DOWNLINK_DEPTH> = Channel::new();

/// Raised by the data port after it wrote a downlink packet to the host.
pub(crate) static DELIVERED: Signal<Raw, ()> = Signal::new();

/// `SET_FREQ` from the control task to the radio task.
pub(crate) static RADIO_COMMAND: Channel<Raw, RadioCommand, 1> = Channel::new();

/// The radio task's answer to a `SET_FREQ`: whether it retuned.
pub(crate) static RADIO_REPLY: Signal<Raw, bool> = Signal::new();

/// Raised to reboot into BOOTSEL once the last TM frame is out.
pub(crate) static BOOTSEL: Signal<Raw, ()> = Signal::new();

/// Milliseconds since boot, the time every state machine runs on.
pub(crate) fn now_ms() -> u64 {
    embassy_time::Instant::now().as_millis()
}

/// Sends a report if the channel has room, and drops it if not.
pub(crate) fn report(report: Report) {
    // A full channel drops the report: the host is not reading the control
    // port, and nothing may wait for it.
    let _dropped = REPORTS.try_send(report);
}
