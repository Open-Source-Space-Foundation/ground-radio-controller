//! The Ebyte E22-400M30S module: an SX1268 with a TCXO and a 30 dBm PA, on
//! both sticks. What differs between boards is the pins, not the module.

use crate::LoraPhy;
use crate::sx126x::Config;

/// The `SET_FREQ` range of the module: about 410 to 493 MHz. To confirm
/// against the datasheet.
pub const FREQUENCY_RANGE_HZ: (u32, u32) = (410_000_000, 493_000_000);

/// The `SET_TX_POWER` range of the module, ends included: the SX1268's own
/// output, -9 to +22 dBm (DS_SX1268 13.4.4). The module's PA adds about 8 dB
/// after it, so +22 is about +30 dBm at the antenna port.
pub const TX_POWER_RANGE_DBM: (i8, i8) = (-9, BOOT_TX_POWER_DBM);

/// The chip's transmit power at boot, in dBm: full drive.
pub const BOOT_TX_POWER_DBM: i8 = 22;

/// The SX1268 settings for this module and the link's PHY, tuned to
/// `frequency_hz`.
#[must_use]
pub const fn config(phy: LoraPhy, frequency_hz: u32) -> Config {
    Config {
        tcxo: Some((2, 4)), // DIO3 supplies 1.8 V, 4 ms to start
        dcdc: true,
        rx_boosted: true,
        tx_power_dbm: BOOT_TX_POWER_DBM,
        phy,
        frequency_hz,
    }
}
