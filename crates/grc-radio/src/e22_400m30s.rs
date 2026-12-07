//! The Ebyte E22-400M30S module: an SX1268 with a TCXO and a 30 dBm PA, on
//! both sticks. What differs between boards is the pins, not the module.

use crate::LoraPhy;
use crate::sx126x::Config;

/// The `SET_FREQ` range of the module: about 410 to 493 MHz. To confirm
/// against the datasheet.
pub const FREQUENCY_RANGE_HZ: (u32, u32) = (410_000_000, 493_000_000);

/// The SX1268 settings for this module and the link's PHY, tuned to
/// `frequency_hz`.
#[must_use]
pub const fn config(phy: LoraPhy, frequency_hz: u32) -> Config {
    Config {
        tcxo: Some((2, 4)), // DIO3 supplies 1.8 V, 4 ms to start
        dcdc: true,
        rx_boosted: true,
        tx_power_dbm: 22,
        phy,
        frequency_hz,
    }
}
