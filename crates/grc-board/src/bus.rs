//! What the tasks share: channels, signals and the frame pool.
//!
//! Every producer that must never wait (the radio, the control task) uses
//! `try_send`, and a full channel drops the report: nothing in the stick
//! blocks on the host reading a port.

use core::cell::RefCell;
use core::sync::atomic::AtomicBool;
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
pub struct Packet {
    /// Bytes in use.
    pub len: usize,
    /// The payload; only the first `len` bytes count.
    pub bytes: [u8; MAX_LORA_PAYLOAD],
}

/// A command for the radio task.
#[derive(Clone, Copy)]
pub enum RadioCommand {
    /// Retune to this frequency in Hz. The reply carries `seq` back, so a
    /// late answer to an earlier command is never taken for this one.
    SetFrequency {
        /// The command's sequence number.
        seq: u32,
        /// The frequency in Hz.
        hz: u32,
        /// When the sender stops waiting, in `now_ms` time. A command the
        /// radio reaches later is refused, not run: the operator was told it
        /// failed.
        deadline_ms: u64,
    },
    /// Change the spreading factor. The reply and the deadline work as for
    /// [`Self::SetFrequency`].
    SetSpreadingFactor {
        /// The command's sequence number.
        seq: u32,
        /// The spreading factor.
        sf: u8,
        /// When the sender stops waiting, in `now_ms` time.
        deadline_ms: u64,
    },
    /// Enable or disable uplink transmission. The reply and the deadline work
    /// as for [`Self::SetFrequency`].
    SetTransmit {
        /// The command's sequence number.
        seq: u32,
        /// Whether uplink transmission is enabled.
        enabled: bool,
        /// When the sender stops waiting, in `now_ms` time.
        deadline_ms: u64,
    },
    /// Start or stop an unmodulated continuous wave carrier.
    ContinuousWave {
        /// The command's sequence number.
        seq: u32,
        /// `true` to start CW, `false` to stop.
        active: bool,
        /// Bounded duration in seconds (`0` when stopping).
        duration_s: u32,
        /// When the sender stops waiting, in `now_ms` time.
        deadline_ms: u64,
    },
}

/// How the stick resets after flushing its last TM frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResetKind {
    /// Reboot into the chip's ROM USB bootloader (BOOTSEL).
    Bootsel,
    /// Warm-restart the chip back into firmware.
    WarmRestart,
}

/// Everything the tasks share. A board declares one `static BUS: Bus =
/// Bus::new()` and gives each task a reference, so a host test can build its
/// own and run the tasks against a fake radio.
pub struct Bus {
    /// Uplink frames, as handles into [`Self::pool`], waiting for the radio.
    pub uplink: Channel<Raw, Handle, UPLINK_QUEUE_DEPTH>,
    /// Frame buffers for the uplink: 16 queued and one in flight.
    pub pool: Mutex<Raw, RefCell<FramePool>>,
    /// Events and telemetry for the control port.
    pub reports: Channel<Raw, Report, REPORTS_DEPTH>,
    /// Received packets for the data port.
    pub downlink: Channel<Raw, Packet, DOWNLINK_DEPTH>,
    /// Raised by the data port after it wrote a downlink packet to the host.
    pub delivered: Signal<Raw, ()>,
    /// Radio commands (`SET_FREQ`, `SET_SPREADING_FACTOR`, `TRANSMIT`,
    /// `CONTINUOUS_WAVE`) from the control task to the radio task.
    pub radio_command: Channel<Raw, RadioCommand, 1>,
    /// The radio task's answer to a radio command: the command's `seq` and
    /// whether it succeeded.
    pub radio_reply: Signal<Raw, (u32, bool)>,
    /// True while the radio task is actively transmitting an uplink frame.
    pub tx_in_flight: AtomicBool,
    /// Raised to reset or enter the bootloader once the last TM frame is out.
    pub reset: Signal<Raw, ResetKind>,
    /// Raised by the control port once the host writes bytes on USB.
    pub host_connected: Signal<Raw, ()>,
}

impl Bus {
    /// An empty bus.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            uplink: Channel::new(),
            pool: Mutex::new(RefCell::new(FramePool::new())),
            reports: Channel::new(),
            downlink: Channel::new(),
            delivered: Signal::new(),
            radio_command: Channel::new(),
            radio_reply: Signal::new(),
            tx_in_flight: AtomicBool::new(false),
            reset: Signal::new(),
            host_connected: Signal::new(),
        }
    }

    /// Sends a report if the channel has room, and drops it if not.
    pub fn report(&self, report: Report) {
        // A full channel drops the report: the host is not reading the
        // control port, and nothing may wait for it.
        let _dropped = self.reports.try_send(report);
    }
}

impl Default for Bus {
    fn default() -> Self {
        Self::new()
    }
}

/// Milliseconds since boot, the time every state machine runs on.
pub fn now_ms() -> u64 {
    embassy_time::Instant::now().as_millis()
}
