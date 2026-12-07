//! The `Radio` trait, the SX126x driver and a host fake.
//!
//! The trait is the seam between the stick's policy (`grc-stick`) and a chip.
//! The SX126x driver is the first adapter and the fake the second, so the
//! radio task's tests run on the host. Both sticks carry an SX1262 (an
//! E22-400M30S), so this one driver serves both boards. An SX1276 would be the
//! next adapter if a board needed one.
//!
//! The driver is a thin one of our own rather than `lora-phy`, for the reasons
//! step 1 found: `lora-phy` cannot idle in `STDBY_XOSC`, waits a fixed TCXO
//! delay on every start, and its `rx()` cannot be cancelled safely, while the
//! radio task waits for a frame, a command and the radio at once.
#![cfg_attr(not(test), no_std)]
#![deny(unreachable_pub)]

#[cfg(test)]
extern crate std;

pub mod e22_400m30s;
pub mod fake;
pub mod sx126x;

/// LoRa bandwidth.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Bandwidth {
    /// 125 kHz.
    Khz125,
    /// 250 kHz.
    Khz250,
    /// 500 kHz.
    Khz500,
}

/// LoRa coding rate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CodingRate {
    /// 4/5.
    Cr4_5,
    /// 4/6.
    Cr4_6,
    /// 4/7.
    Cr4_7,
    /// 4/8.
    Cr4_8,
}

/// The LoRa settings of the link, in terms no chip owns. Both sticks must use
/// the same ones, so each board takes them from one place and its radio module
/// converts them to its chip's registers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoraPhy {
    /// Spreading factor, 5 to 12.
    pub spreading_factor: u8,
    /// Bandwidth.
    pub bandwidth: Bandwidth,
    /// Coding rate.
    pub coding_rate: CodingRate,
    /// Preamble length in symbols.
    pub preamble: u16,
    /// The public LoRaWAN sync word (`true`) or the private network's.
    pub public_network: bool,
}

/// What the radio reported about a received packet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RxMeta {
    /// Bytes written to the buffer.
    pub len: usize,
    /// RSSI of the packet in dBm.
    pub rssi_dbm: i16,
    /// SNR of the packet in dB.
    pub snr_db: i8,
}

/// A LoRa radio the stick's task drives.
///
/// Every method that waits is safe to cancel while it waits, except where
/// noted: dropping a future that is in the middle of a command can leave the
/// chip in the state that command was changing, so the task only cancels
/// `irq`.
#[allow(async_fn_in_trait)] // the tasks are single-threaded: no Send bound needed
pub trait Radio {
    /// What a failed command reports.
    type Error: core::fmt::Debug;

    /// Resets the chip and configures it for the PHY, ready for `start_rx`.
    async fn init(&mut self) -> Result<(), Self::Error>;

    /// Sends one packet and waits until it is on the air. Not cancel-safe
    /// except while waiting for the chip; the task wraps it in a timeout.
    async fn send(&mut self, payload: &[u8]) -> Result<(), Self::Error>;

    /// Retunes and keeps the PHY settings.
    async fn set_frequency(&mut self, hz: u32) -> Result<(), Self::Error>;

    /// Starts continuous reception.
    async fn start_rx(&mut self) -> Result<(), Self::Error>;

    /// Waits until the chip signals an event: a packet, or a CRC error.
    /// Cancel-safe.
    async fn irq(&mut self);

    /// Reads what `irq` signalled. `Ok(None)` when it was not a good packet.
    async fn read_packet(&mut self, buf: &mut [u8]) -> Result<Option<RxMeta>, Self::Error>;
}
