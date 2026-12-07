//! The Ebyte E22-400M30S module: an SX1262 with a TCXO and a 30 dBm PA, on
//! both sticks. What differs between boards is the pins, not the module.

use crate::sx126x::Config;
use crate::{Bandwidth, CodingRate, LoraPhy};

/// The `SET_FREQ` range of the module: about 410 to 493 MHz. To confirm
/// against the datasheet.
pub const FREQUENCY_RANGE_HZ: (u32, u32) = (410_000_000, 493_000_000);

/// The SX1262 settings for this module and the link's PHY, tuned to
/// `frequency_hz`.
#[must_use]
pub const fn config(phy: LoraPhy, frequency_hz: u32) -> Config {
    Config {
        tcxo: Some((2, 4)), // DIO3 supplies 1.8 V, 4 ms to start
        dcdc: true,
        rx_boosted: true,
        tx_power_dbm: 22,
        spreading_factor: phy.spreading_factor,
        bandwidth: match phy.bandwidth {
            Bandwidth::Khz125 => 4,
            Bandwidth::Khz250 => 5,
            Bandwidth::Khz500 => 6,
        },
        coding_rate: match phy.coding_rate {
            CodingRate::Cr4_5 => 1,
            CodingRate::Cr4_6 => 2,
            CodingRate::Cr4_7 => 3,
            CodingRate::Cr4_8 => 4,
        },
        preamble: phy.preamble,
        sync_word: if phy.public_network { 0x3444 } else { 0x1424 },
        frequency_hz,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHY: LoraPhy = LoraPhy {
        spreading_factor: 8,
        bandwidth: Bandwidth::Khz125,
        coding_rate: CodingRate::Cr4_5,
        preamble: 8,
        public_network: false,
    };

    #[test]
    fn the_link_phy_becomes_the_register_codes_the_v2_ran_with() {
        let config = config(PHY, 437_400_000);
        assert_eq!(
            (
                config.spreading_factor,
                config.bandwidth,
                config.coding_rate
            ),
            (8, 4, 1)
        );
        assert_eq!((config.preamble, config.sync_word), (8, 0x1424));
    }

    #[test]
    fn the_public_network_has_its_own_sync_word() {
        let public = LoraPhy {
            public_network: true,
            ..PHY
        };
        assert_eq!(config(public, 437_400_000).sync_word, 0x3444);
    }
}
