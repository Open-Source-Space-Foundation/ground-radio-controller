//! The `Radio` trait, the SX126x and SX127x drivers and a host fake.
//!
//! The trait is the seam between the stick's policy (`grc-stick`) and a chip.
//! The SX126x driver is the first adapter and the fake the second, so the
//! radio task's tests run on the host. The v2, v3 and v5e carry an SX1268 (in an
//! E22-400M30S module), the v1 an SX1276, so each family has its driver.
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
pub mod hope_rf;
pub mod sx126x;
pub mod sx127x;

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

impl CodingRate {
    /// The register code both chip families use: 1 for 4/5 up to 4 for 4/8.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Cr4_5 => 1,
            Self::Cr4_6 => 2,
            Self::Cr4_7 => 3,
            Self::Cr4_8 => 4,
        }
    }
}

impl Bandwidth {
    /// The bandwidth in hertz.
    #[must_use]
    pub const fn hz(self) -> u32 {
        match self {
            Self::Khz125 => 125_000,
            Self::Khz250 => 250_000,
            Self::Khz500 => 500_000,
        }
    }
}

/// A symbol longer than this needs low data rate optimization (16 ms; the
/// SX126x datasheet's 16.38 ms differs only for a PHY no board runs).
const LDRO_SYMBOL_US: u32 = 16_000;

impl LoraPhy {
    /// How long one symbol lasts, in microseconds.
    #[must_use]
    pub fn symbol_us(&self) -> u32 {
        let symbols = 1_u64 << self.spreading_factor.min(16);
        let us = symbols.saturating_mul(1_000_000) / u64::from(self.bandwidth.hz());
        u32::try_from(us).unwrap_or(u32::MAX)
    }

    /// Whether the chip must use low data rate optimization: both drivers
    /// follow this one rule.
    #[must_use]
    pub fn low_data_rate_optimize(&self) -> bool {
        self.symbol_us() > LDRO_SYMBOL_US
    }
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
    /// The chip's estimate of how far the packet's carrier sat from the
    /// frequency it listened on, in Hz: Doppler plus both oscillators' offsets.
    pub freq_error_hz: i32,
}

/// Sign-extends the 20-bit two's-complement frequency error both chip
/// families report in three registers, most significant byte first.
#[must_use]
pub const fn freq_error_raw(bytes: [u8; 3]) -> i32 {
    let raw = ((bytes[0] as u32 & 0x0F) << 16) | ((bytes[1] as u32) << 8) | bytes[2] as u32;
    ((raw << 12) as i32) >> 12
}

/// Broad cause of a radio driver failure, independent of the chip family.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RadioErrorKind {
    /// An SPI transfer failed.
    Spi,
    /// A control or interrupt pin failed.
    Pin,
    /// The chip stayed busy past its deadline.
    Busy,
    /// The chip rejected a command or did not report completion.
    Chip,
    /// The requested PHY or setting is not supported by this driver.
    Unsupported,
}

/// Classifies a driver error into a chip-independent [`RadioErrorKind`].
pub trait ErrorKind {
    /// The broad cause of this error.
    fn kind(&self) -> RadioErrorKind;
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
    type Error: core::fmt::Debug + ErrorKind;

    /// Resets the chip and configures it for the PHY, ready for `start_rx`.
    async fn init(&mut self) -> Result<(), Self::Error>;

    /// Sends one packet and waits until it is on the air. Not cancel-safe
    /// except while waiting for the chip; the task wraps it in a timeout.
    async fn send(&mut self, payload: &[u8]) -> Result<(), Self::Error>;

    /// Retunes and keeps the PHY settings. After a failure the chip may be on
    /// either carrier: the caller retunes again to a carrier it knows.
    async fn set_frequency(&mut self, hz: u32) -> Result<(), Self::Error>;

    /// Changes the spreading factor and keeps the rest of the PHY and the
    /// carrier. Both ends of the link must use the same one. `start_rx` runs
    /// after it. After a failure the chip may be on either: the caller sets
    /// one it knows.
    async fn set_spreading_factor(&mut self, sf: u8) -> Result<(), Self::Error>;

    /// The transmit power the chip is configured for, in dBm: the boot one
    /// until `set_tx_power` records another. It is the chip's own output
    /// setting, before any amplifier on the module, and a value the driver
    /// wrote: neither chip family can report the power it puts out.
    fn tx_power_dbm(&self) -> i8;

    /// Changes the chip's transmit power and keeps the PHY and the carrier.
    /// Every packet and carrier after it uses the new power. The caller
    /// range-checks `dbm` against the module's range; the driver clamps it to
    /// the chip's own as a last guard. `start_rx` runs after it. After a
    /// failure the chip may use either power: the caller sets one it knows.
    async fn set_tx_power(&mut self, dbm: i8) -> Result<(), Self::Error>;

    /// Starts continuous reception. Pending events are cleared first, so one
    /// the task could not handle does not wake it again at once.
    async fn start_rx(&mut self) -> Result<(), Self::Error>;

    /// Waits until the chip signals an event: a packet, or a CRC error. An
    /// error means the interrupt pin failed, so no event can be waited for.
    /// Cancel-safe.
    async fn irq(&mut self) -> Result<(), Self::Error>;

    /// Reads what `irq` signalled. `Ok(None)` when it was not a good packet.
    async fn read_packet(&mut self, buf: &mut [u8]) -> Result<Option<RxMeta>, Self::Error>;

    /// Starts transmitting an unmodulated continuous wave carrier on the
    /// current frequency.
    async fn start_cw(&mut self) -> Result<(), Self::Error>;

    /// Stops continuous wave transmission and restores LoRa standby.
    async fn stop_cw(&mut self) -> Result<(), Self::Error>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_coding_rate_codes_run_from_1_to_4() {
        let codes = [
            CodingRate::Cr4_5,
            CodingRate::Cr4_6,
            CodingRate::Cr4_7,
            CodingRate::Cr4_8,
        ]
        .map(CodingRate::code);
        assert_eq!(codes, [1, 2, 3, 4]);
    }
}
