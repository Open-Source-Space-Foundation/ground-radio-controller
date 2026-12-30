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
///
/// `LEN` is always `TM_FRAME_LEN` on the stick. The Kani proofs use a short
/// frame, because they do not finish on 1024 bytes.
#[derive(Debug)]
pub struct TmFrameBuilder<const LEN: usize = TM_FRAME_LEN> {
    frame: [u8; LEN],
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
}

impl<const LEN: usize> TmFrameBuilder<LEN> {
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
        LEN.saturating_sub(HEADER_LEN).saturating_sub(TRAILER_LEN)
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
    pub fn finish(&mut self) -> &[u8; LEN] {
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
        let crc_at = LEN.saturating_sub(TRAILER_LEN);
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

/// Kani proofs of the frame layout: `cargo kani -p grc-ccsds -Z stubbing`.
///
/// Each proof starts from any builder that keeps the invariant, not from a
/// sequence of pushes, so one step covers a frame with any number of packets.
///
/// They run on a 64-byte frame with a stub for the CRC, and do not check the
/// frame header. `every_fill_level_ends_in_one_idle_packet` covers 1024 bytes:
/// whether a packet fits, and the fill after it, depend only on the bytes used
/// once it is in, so one packet of every length is enough there.
#[cfg(kani)]
mod proofs {
    use super::*;

    const LEN: usize = 64;
    type Builder = TmFrameBuilder<LEN>;

    /// The invariant: after `used` bytes there is room for an idle packet, or
    /// no room at all.
    fn is_fillable(used: usize) -> bool {
        used == Builder::capacity() || used.saturating_add(MIN_PACKET) <= Builder::capacity()
    }

    fn any_builder() -> Builder {
        let used = kani::any();
        kani::assume(is_fillable(used));
        Builder {
            frame: kani::any(),
            used,
            frame_count: kani::any(),
        }
    }

    fn any_index() -> usize {
        let at = kani::any();
        kani::assume(at < LEN);
        at
    }

    /// Any CRC, so the layout is proved without the loop over the frame.
    fn any_crc(_: &[u8]) -> u16 {
        kani::any()
    }

    /// What is left after a push is nothing, or holds an idle packet.
    ///
    /// Source: CCSDS 132.0-B-3, §4.2.2.5, p.4-16 (the shortest idle packet is 7 octets); packets
    /// never span frames: project policy.
    #[kani::proof]
    fn push_never_leaves_an_unfillable_gap() {
        let mut builder = any_builder();
        let used = builder.used;
        let packet: [u8; LEN] = kani::any();
        let packet = kani::slice::any_slice_of_array(&packet);
        let accepted = builder.push(packet);
        assert!(is_fillable(builder.used));
        assert!(accepted == is_fillable(used + packet.len()));
        kani::cover!(accepted);
        kani::cover!(!accepted);
    }

    /// A packet goes right after the one before it, and a refused push changes nothing.
    ///
    /// Source: CCSDS 132.0-B-3, §4.2.2.2, p.4-16 (packets are concatenated); a refused push
    /// changes nothing: project policy.
    #[kani::proof]
    fn push_writes_the_packet_and_nothing_else() {
        let mut builder = any_builder();
        let (used, frame_count) = (builder.used, builder.frame_count);
        let at = any_index();
        let before = builder.frame[at];
        let packet: [u8; LEN] = kani::any();
        let packet = kani::slice::any_slice_of_array(&packet);
        let added = if builder.push(packet) {
            packet.len()
        } else {
            0
        };
        assert!(builder.used == used + added && builder.frame_count == frame_count);
        let start = HEADER_LEN + used;
        if at >= start && at < start + added {
            assert!(builder.frame[at] == packet[at - start]);
        } else {
            assert!(builder.frame[at] == before);
        }
    }

    /// The fill is one idle packet of 0x44 that ends where the CRC starts.
    ///
    /// Source: CCSDS 133.0-B-2, §4.1.3.3.4.4, p.4-4 (idle APID), §4.1.3.5, p.4-6 (the length field
    /// is one less than the data length); one packet, and 0x44: project policy.
    #[kani::proof]
    #[kani::stub(crc16, any_crc)]
    fn the_fill_is_one_idle_packet_that_ends_at_the_crc() {
        let mut builder = any_builder();
        let start = HEADER_LEN + builder.used;
        let crc_at = LEN - TRAILER_LEN;
        let at = any_index();
        let before = builder.frame[at];
        let frame = builder.finish();
        if start < crc_at {
            assert!(frame[start..start + 4] == [0x07, 0xFF, 0xC0, 0x00]);
            let token = u16::from_be_bytes([frame[start + 4], frame[start + 5]]);
            assert!(start + HEADER_LEN_PACKET + usize::from(token) + 1 == crc_at);
        }
        if at >= HEADER_LEN && at < start {
            assert!(frame[at] == before);
        }
        if at >= start + HEADER_LEN_PACKET && at < crc_at {
            assert!(frame[at] == FILL);
        }
        kani::cover!(start == crc_at);
        kani::cover!(start + MIN_PACKET == crc_at);
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)] // tests may panic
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

    #[test]
    fn every_fill_level_ends_in_one_idle_packet() {
        let capacity = TM_FRAME_LEN - HEADER_LEN - TRAILER_LEN;
        let crc_at = TM_FRAME_LEN - TRAILER_LEN;
        for len in 0..=TM_FRAME_LEN {
            let mut builder = TmFrameBuilder::new();
            let fits = len == capacity || len + MIN_PACKET <= capacity;
            assert_eq!(builder.push(&vec![0xA5; len]), fits, "{len}");
            if !fits {
                continue;
            }
            let frame = builder.finish();
            assert!(is_valid(frame), "{len}");
            let (packet, idle) = frame[HEADER_LEN..crc_at].split_at(len);
            assert!(packet.iter().all(|b| *b == 0xA5), "{len}");
            if let Some((head, data)) = idle.split_at_checked(HEADER_LEN_PACKET) {
                let token = u16::try_from(data.len() - 1).unwrap().to_be_bytes();
                assert_eq!(head, [0x07, 0xFF, 0xC0, 0x00, token[0], token[1]]);
                assert!(data.iter().all(|b| *b == FILL), "{len}");
            }
        }
    }
}
