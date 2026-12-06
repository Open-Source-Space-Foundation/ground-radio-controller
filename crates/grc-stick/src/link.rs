//! The LoRa link framing: a 4-byte all-zero header in front of the TC frame.
//!
//! The header and the rejection of packets shorter than it are link protocol,
//! not chip behavior, so they live above the `Radio` trait and the v3 adapter
//! does not repeat them.

use crate::config::{LINK_HEADER_LEN, MAX_LORA_PAYLOAD};

/// Writes the header and `frame` into `out`. Returns the packet length, or
/// `None` if the frame is longer than a LoRa payload allows.
pub fn build_packet(frame: &[u8], out: &mut [u8; MAX_LORA_PAYLOAD]) -> Option<usize> {
    let len = frame.len().checked_add(LINK_HEADER_LEN)?;
    let (header, body) = out.get_mut(..len)?.split_at_mut(LINK_HEADER_LEN);
    header.fill(0);
    body.copy_from_slice(frame);
    Some(len)
}

/// The host's part of a received packet. `None` for a packet shorter than the
/// header, which is dropped; today's firmware computes `size - 4` on it and
/// underflows.
#[must_use]
pub fn strip_header(packet: &[u8]) -> Option<&[u8]> {
    packet.get(LINK_HEADER_LEN..)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)] // tests may panic
mod tests {
    use super::*;

    #[test]
    fn a_packet_is_four_zero_bytes_then_the_frame() {
        let mut out = [0xFF; MAX_LORA_PAYLOAD];
        let len = build_packet(&[1, 2, 3], &mut out).unwrap();
        assert_eq!(&out[..len], &[0, 0, 0, 0, 1, 2, 3]);
    }

    #[test]
    fn a_248_byte_frame_fills_a_lora_payload() {
        let mut out = [0; MAX_LORA_PAYLOAD];
        assert_eq!(build_packet(&[7; 248], &mut out), Some(252));
        assert_eq!(build_packet(&[7; 249], &mut out), None);
    }

    #[test]
    fn the_header_is_stripped_from_a_received_packet() {
        assert_eq!(strip_header(&[9, 9, 9, 9, 5, 6]), Some(&[5, 6][..]));
    }

    #[test]
    fn a_packet_shorter_than_the_header_is_rejected() {
        for len in 0..4 {
            assert_eq!(strip_header(&[1; 3][..len]), None);
        }
        assert_eq!(strip_header(&[1; 4]), Some(&[][..]));
    }
}
