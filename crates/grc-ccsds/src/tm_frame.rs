//! TM frames: 1024 bytes with the CRC-16 at the end. What is left after the last
//! packet is one idle space packet (APID 0x7FF) whose data is 0x44, as the
//! Zephyr stick sends it: the GDS reassembles packets from the first header
//! pointer and the packet lengths, so the fill must be a packet itself.

use crate::{SCID, VCID, crc16};

/// Length of every TM frame the stick sends.
pub const TM_FRAME_LEN: usize = 1024;

const HEADER_LEN: usize = 6;
const TRAILER_LEN: usize = 2;
const FILL: u8 = 0x44;
/// The APID of an idle packet.
const IDLE_APID: u16 = 0x07FF;
/// A space packet needs a header and at least one data byte.
const MIN_PACKET: usize = HEADER_LEN_PACKET + 1;
const HEADER_LEN_PACKET: usize = 6;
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
    /// fit in what is left of the frame, or would leave a gap of 1 to 6 bytes
    /// that no idle packet can fill.
    pub fn push(&mut self, packet: &[u8]) -> bool {
        let start = HEADER_LEN.saturating_add(self.used);
        let end = start.saturating_add(packet.len());
        let used_after = self.used.saturating_add(packet.len());
        let left = Self::capacity().saturating_sub(used_after);
        if used_after > Self::capacity() || (left > 0 && left < MIN_PACKET) {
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
            // `push` keeps the gap at 0 or at least 7 bytes, so it always holds
            // an idle packet: header, then 0x44 for the rest.
            fill.fill(FILL);
            let data_len = fill.len().saturating_sub(HEADER_LEN_PACKET);
            let token = u16::try_from(data_len.saturating_sub(1)).unwrap_or(0);
            let [a, b] = IDLE_APID.to_be_bytes();
            let [c, d] = 0xC000_u16.to_be_bytes();
            let [e, f] = token.to_be_bytes();
            if let Some(head) = fill.get_mut(..HEADER_LEN_PACKET) {
                head.copy_from_slice(&[a, b, c, d, e, f]);
            }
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
    fn the_rest_of_the_frame_is_one_idle_packet_of_0x44() {
        let mut builder = TmFrameBuilder::new();
        assert!(builder.push(&[1, 2, 3]));
        let frame = *builder.finish();
        // Header: version 0, TM, APID 0x7FF, unsegmented, then the length.
        let data_len = TM_FRAME_LEN - 2 - 9 - 6;
        let token = u16::try_from(data_len - 1).unwrap().to_be_bytes();
        assert_eq!(&frame[9..15], &[0x07, 0xFF, 0xC0, 0x00, token[0], token[1]]);
        assert!(frame[15..TM_FRAME_LEN - 2].iter().all(|b| *b == 0x44));
    }

    #[test]
    fn a_packet_that_would_leave_a_gap_too_small_for_an_idle_packet_is_refused() {
        let mut builder = TmFrameBuilder::new();
        assert!(builder.push(&[1; 1000]));
        // 16 bytes are left: 10 leaves 6, which no idle packet fits in.
        assert!(!builder.push(&[2; 10]));
        assert!(builder.push(&[2; 9]));
        assert!(builder.push(&[2; 7]));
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
