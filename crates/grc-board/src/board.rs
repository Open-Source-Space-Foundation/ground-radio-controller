//! What a board tells the shared tasks about itself.

use grc_radio::{Bandwidth, CodingRate, LoraPhy};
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
    /// Reboots into the chip's bootloader, or `None` when the board has no
    /// remote way in: the control port then reports the request unsupported
    /// and never reboots.
    pub bootloader: Option<fn() -> !>,
}

/// The spreading factor, from the build: `GRC_SF=7` or `8`. The CI images run
/// SF8 and the local builds SF7; the spike targets both (ADR 0007).
const SPREADING_FACTOR: u8 = match option_env!("GRC_SF") {
    None => 7,
    Some(sf) if sf.len() == 1 && sf.as_bytes()[0] == b'7' => 7,
    Some(sf) if sf.len() == 1 && sf.as_bytes()[0] == b'8' => 8,
    // A typo must not build an image that cannot talk to its peer.
    Some(_) => panic!("GRC_SF must be 7 or 8"),
};

/// The link's LoRa settings. Both sticks must agree, so every board takes
/// them from here.
pub const PHY: LoraPhy = LoraPhy {
    spreading_factor: SPREADING_FACTOR,
    bandwidth: Bandwidth::Khz125,
    coding_rate: CodingRate::Cr4_5,
    preamble: 8,
    public_network: false,
};
