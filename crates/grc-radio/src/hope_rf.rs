//! The HopeRF module on the v1: an SX1276 on its PA_BOOST pin.

use crate::LoraPhy;
use crate::sx127x::Config;

/// The `SET_FREQ` range of the module: the 433 MHz band of the RFM96 family,
/// about 410 to 525 MHz. To confirm against the module's datasheet.
pub const FREQUENCY_RANGE_HZ: (u32, u32) = (410_000_000, 525_000_000);

/// The SX1276 settings for this module and the link's PHY, tuned to
/// `frequency_hz`.
#[must_use]
pub const fn config(phy: LoraPhy, frequency_hz: u32) -> Config {
    Config {
        tx_power_dbm: 20,
        phy,
        frequency_hz,
    }
}
