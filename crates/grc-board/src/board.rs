//! What a board tells the shared tasks about itself.

use grc_radio::{Bandwidth, CodingRate, LoraPhy};
use grc_stick::config::BOOT_SPREADING_FACTOR;
use grc_stick::serial::ChipId;

/// The facts about a board the shared tasks need. A board builds one in its
/// `main` and hands it to the control port. The chip-specific work stays in
/// the board crate; this carries only its result.
#[derive(Clone, Copy)]
pub struct Board {
    /// The chip's unique id: the USB serial and the bootloader key come from it.
    pub chip_id: ChipId,
    /// The `SET_FREQ` range of the board's radio module, in hertz.
    pub frequency_range_hz: (u32, u32),
    /// The `SET_TX_POWER` range of the board's radio module, in dBm.
    pub tx_power_range_dbm: (i8, i8),
    /// Reboots into the chip's USB DFU bootloader, or `None` when the board has
    /// no remote way in: the control port then reports the request unsupported
    /// and never reboots.
    pub bootloader: Option<fn() -> !>,
    /// Marks a trial-booted image confirmed in the bootloader state partition.
    /// Returns `true` on success (or when already confirmed).
    pub confirm_boot: fn() -> bool,
    /// Warm-restarts the whole chip, USB controller included, so the host sees
    /// the stick leave and come back.
    pub reset: fn() -> !,
    /// The board's release name, matching `crates/boards.toml`.
    pub board_name: &'static str,
    /// The firmware commit hash from `GRC_VERSION`.
    pub version: &'static str,
}

/// The link's LoRa settings. Both sticks must agree, so every board takes
/// them from here.
pub const PHY: LoraPhy = LoraPhy {
    spreading_factor: BOOT_SPREADING_FACTOR,
    bandwidth: Bandwidth::Khz125,
    coding_rate: CodingRate::Cr4_5,
    preamble: 8,
    public_network: false,
};
