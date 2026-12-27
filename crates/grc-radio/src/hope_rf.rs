//! The HopeRF module on the v1: an SX1276 on its PA_BOOST pin.

use crate::LoraPhy;
use crate::sx127x::Config;

/// The `SET_FREQ` range of the module: the 433 MHz band of the RFM96 family,
/// about 410 to 525 MHz. To confirm against the module's datasheet.
pub const FREQUENCY_RANGE_HZ: (u32, u32) = (410_000_000, 525_000_000);

/// The `SET_TX_POWER` range of the module, ends included: 2 to 17 dBm on
/// PA_BOOST. The boot +20 dBm needs the high-power DAC, which the SX1276
/// allows only at 1 % duty (DS_SX1276 5.4.3), so a command cannot ask for it.
pub const TX_POWER_RANGE_DBM: (i8, i8) = (2, 17);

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
