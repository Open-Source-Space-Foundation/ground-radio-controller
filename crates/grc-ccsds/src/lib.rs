//! CCSDS framing for the stick: CRC-16/CCITT, TC frame detection, space
//! packets and TM frame building.
//!
//! Every function here takes bytes and returns values. There is no I/O and no
//! allocation, and input never panics (architecture §4.1).
#![no_std]
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

/// Largest TC frame the stick relays: one LoRa packet minus its 4-byte header.
pub const MAX_TC_FRAME_LEN: usize = 248;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tc_frame_and_its_link_header_fit_one_lora_packet() {
        const LINK_HEADER_LEN: usize = 4;
        const LORA_MAX_PAYLOAD: usize = 252;
        assert_eq!(MAX_TC_FRAME_LEN + LINK_HEADER_LEN, LORA_MAX_PAYLOAD);
    }
}
