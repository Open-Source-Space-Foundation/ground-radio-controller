//! TM frames: 1024 bytes with the CRC-16 at the end, filled with 0x44 after
//! the last packet. The GDS discards the fill byte by byte (a 0x44 is not a
//! version 0 packet header), so no idle packet is needed.

use crate::{SCID, VCID, crc16};

/// Length of every TM frame the stick sends.
pub const TM_FRAME_LEN: usize = 1024;

const HEADER_LEN: usize = 6;
const TRAILER_LEN: usize = 2;
const FILL: u8 = 0x44;
/// First header pointer value for a frame with no packet at all.
const FHP_IDLE: u16 = 0x07FE;

/// Packs space packets into fixed-size TM frames.
///
/// Packets never span frames. `push` refuses a packet that does not fit, and
/// the caller finishes the frame and pushes it again.
#[derive(Debug)]
pub struct TmFrameBuilder {
    frame: [u8; TM_FRAME_LEN],
    used: usize,
    frame_count: u8,
}

impl Default for TmFrameBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl TmFrameBuilder {
    /// An empty builder; the first frame has count 0.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            frame: [FILL; TM_FRAME_LEN],
            used: 0,
            frame_count: 0,
        }
    }

    /// Bytes of packet data in the frame being built.
    #[must_use]
    pub const fn used(&self) -> usize {
        self.used
    }

    /// Whether no packet has been pushed since the last frame.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.used == 0
    }

    const fn capacity() -> usize {
        TM_FRAME_LEN - HEADER_LEN - TRAILER_LEN
    }

    /// Appends a packet. Returns false, and changes nothing, when it does not
    /// fit in what is left of the frame.
    pub fn push(&mut self, packet: &[u8]) -> bool {
        let start = HEADER_LEN.saturating_add(self.used);
        let end = start.saturating_add(packet.len());
        if self.used.saturating_add(packet.len()) > Self::capacity() {
            return false;
        }
        let Some(dst) = self.frame.get_mut(start..end) else {
            return false;
        };
        dst.copy_from_slice(packet);
        self.used = self.used.saturating_add(packet.len());
        true
    }

    /// Completes the frame: header, fill, CRC. Returns it and starts the next
    /// one, with the frame count advanced.
    pub fn finish(&mut self) -> &[u8; TM_FRAME_LEN] {
        let [scid_hi, scid_lo] = ((SCID << 4) | (u16::from(VCID) << 1)).to_be_bytes();
        let fhp = if self.used == 0 { FHP_IDLE } else { 0 };
        // Segment length ID 0b11 (no segmentation), no secondary header.
        let [status_hi, status_lo] = (0x1800 | fhp).to_be_bytes();
        let count = self.frame_count;
        let header = [scid_hi, scid_lo, count, count, status_hi, status_lo];
        if let Some(dst) = self.frame.get_mut(..HEADER_LEN) {
            dst.copy_from_slice(&header);
        }
        let fill_from = HEADER_LEN.saturating_add(self.used);
        let crc_at = TM_FRAME_LEN.saturating_sub(TRAILER_LEN);
        if let Some(fill) = self.frame.get_mut(fill_from..crc_at) {
            fill.fill(FILL);
        }
        let crc = self.frame.get(..crc_at).map_or(0, crc16);
        if let Some(dst) = self.frame.get_mut(crc_at..) {
            dst.copy_from_slice(&crc.to_be_bytes());
        }
        self.used = 0;
        self.frame_count = self.frame_count.wrapping_add(1);
        &self.frame
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)] // tests may panic
mod tests {
    use super::*;

    fn is_valid(frame: &[u8; TM_FRAME_LEN]) -> bool {
        crc16(&frame[..TM_FRAME_LEN - 2]).to_be_bytes()
            == [frame[TM_FRAME_LEN - 2], frame[TM_FRAME_LEN - 1]]
    }

    #[test]
    fn a_frame_is_1024_bytes_with_a_valid_crc() {
        let mut builder = TmFrameBuilder::new();
        assert!(builder.push(&[0, 4, 0xC0, 0, 0, 0, 0xAB]));
        assert!(is_valid(builder.finish()));
    }

    #[test]
    fn the_header_carries_the_scid_vcid_and_a_packet_at_offset_zero() {
        let mut builder = TmFrameBuilder::new();
        assert!(builder.push(&[1, 2, 3]));
        let frame = *builder.finish();
        assert_eq!(&frame[..6], &[0x04, 0x42, 0, 0, 0x18, 0x00]);
        assert_eq!(&frame[6..9], &[1, 2, 3]);
    }

    #[test]
    fn the_rest_of_the_frame_is_0x44_fill() {
        let mut builder = TmFrameBuilder::new();
        assert!(builder.push(&[1, 2, 3]));
        let frame = *builder.finish();
        assert!(frame[9..TM_FRAME_LEN - 2].iter().all(|b| *b == 0x44));
    }

    #[test]
    fn frame_counts_advance_and_wrap() {
        let mut builder = TmFrameBuilder::new();
        for expected in (0..=255u8).chain([0, 1]) {
            assert!(builder.push(&[9]));
            let frame = *builder.finish();
            assert_eq!((frame[2], frame[3]), (expected, expected));
        }
    }

    #[test]
    fn a_packet_that_does_not_fit_is_refused_and_changes_nothing() {
        let mut builder = TmFrameBuilder::new();
        assert!(builder.push(&[1; 1000]));
        assert!(!builder.push(&[2; 17]));
        assert_eq!(builder.used(), 1000);
        assert!(builder.push(&[2; 16]));
    }

    #[test]
    fn an_empty_frame_is_marked_idle() {
        let mut builder = TmFrameBuilder::new();
        let frame = *builder.finish();
        assert_eq!(&frame[4..6], &[0x1F, 0xFE]);
        assert!(is_valid(&frame));
    }

    #[test]
    fn a_builder_with_a_packet_is_not_empty() {
        let mut builder = TmFrameBuilder::new();
        assert!(builder.is_empty());
        assert!(builder.push(&[1]));
        assert!(!builder.is_empty());
    }

    #[test]
    fn a_finished_frame_leaves_the_builder_empty() {
        let mut builder = TmFrameBuilder::new();
        assert!(builder.push(&[1]));
        let _frame = builder.finish();
        assert!(builder.is_empty());
    }
}
