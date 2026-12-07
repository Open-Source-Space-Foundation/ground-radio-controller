//! The TC frame detector for the data port and the control port.
//!
//! It finds CCSDS TC frames in a byte stream the way F Prime's
//! `CcsdsTcFrameDetector` does today, which five HIL tests pin: it slides one
//! byte at a time until a header matches, takes any SCID and VCID, checks the
//! length against the limit and the CRC-16, and drops junk without a word.

use crate::crc16;

/// Largest TC frame the stick relays: one LoRa packet minus its 4-byte link
/// header.
pub const MAX_TC_FRAME_LEN: usize = 248;

/// Room in the detector: the largest frame plus a USB packet, rounded up
/// (architecture section 9).
pub const TC_RING_LEN: usize = 512;

/// Bytes in the TC frame primary header.
const HEADER_LEN: usize = 5;
/// Bytes in the frame error control field.
const TRAILER_LEN: usize = 2;
/// The header flags the GDS and the data-port senders use: version 0, bypass
/// set, control command clear, reserved 0. The SCID bits are masked out.
const FLAGS_TOKEN: u16 = 0x2000;
const FLAGS_MASK: u16 = 0xFC00;

/// What the detector found at the front of its buffer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    /// Nothing complete yet: feed more bytes.
    NeedMore,
    /// A valid frame of this many bytes is at the front. It stays there until
    /// `consume` is called, so a caller with no free buffer can wait.
    Frame(usize),
    /// A header claimed this many bytes, more than the stick relays. The
    /// first byte was discarded.
    Oversize(usize),
}

/// Finds TC frames in a byte stream.
#[derive(Debug)]
pub struct TcFrameDetector {
    buffer: [u8; TC_RING_LEN],
    /// The pending bytes are `buffer[start..end]`. Discarding junk moves
    /// `start`, so a byte costs no copy; `feed` closes the gap when it needs room.
    start: usize,
    end: usize,
}

impl Default for TcFrameDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl TcFrameDetector {
    /// An empty detector.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            buffer: [0; TC_RING_LEN],
            start: 0,
            end: 0,
        }
    }

    /// The bytes waiting to be framed.
    fn pending(&self) -> &[u8] {
        self.buffer.get(self.start..self.end).unwrap_or(&[])
    }

    /// How many more bytes `feed` takes.
    #[must_use]
    pub fn free(&self) -> usize {
        TC_RING_LEN.saturating_sub(self.pending().len())
    }

    /// Copies as many of `bytes` as fit, and returns how many it took.
    #[cfg_attr(feature = "no-panic", no_panic::no_panic)]
    pub fn feed(&mut self, bytes: &[u8]) -> usize {
        let take = bytes.len().min(self.free());
        if self.end.saturating_add(take) > TC_RING_LEN {
            // Close the gap that discarded bytes left at the front.
            self.buffer.copy_within(self.start..self.end, 0);
            self.end = self.end.saturating_sub(self.start);
            self.start = 0;
        }
        if let (Some(dst), Some(src)) = (
            self.buffer.get_mut(self.end..self.end.saturating_add(take)),
            bytes.get(..take),
        ) {
            dst.copy_from_slice(src);
            self.end = self.end.saturating_add(take);
            take
        } else {
            0
        }
    }

    /// Discards junk and reports the next frame, if one is complete.
    #[cfg_attr(feature = "no-panic", no_panic::no_panic)]
    pub fn step(&mut self) -> Step {
        loop {
            let Some(&[a, b, c, d, _sequence]) = self.pending().first_chunk::<HEADER_LEN>() else {
                return Step::NeedMore;
            };
            let flags_and_scid = u16::from_be_bytes([a, b]);
            let vcid_and_length = u16::from_be_bytes([c, d]);
            if flags_and_scid & FLAGS_MASK != FLAGS_TOKEN {
                self.discard(1);
                continue;
            }
            let frame_len = usize::from(vcid_and_length & 0x03FF).saturating_add(1);
            if frame_len > MAX_TC_FRAME_LEN {
                self.discard(1);
                return Step::Oversize(frame_len);
            }
            if frame_len < HEADER_LEN.saturating_add(TRAILER_LEN) {
                self.discard(1);
                continue;
            }
            let Some(frame) = self.pending().get(..frame_len) else {
                return Step::NeedMore;
            };
            if frame_is_valid(frame) {
                return Step::Frame(frame_len);
            }
            self.discard(1);
        }
    }

    /// The first `len` bytes: the frame `step` reported.
    #[must_use]
    pub fn frame(&self, len: usize) -> &[u8] {
        self.pending().get(..len).unwrap_or(&[])
    }

    /// Drops the first `len` bytes once the frame has been taken.
    pub fn consume(&mut self, len: usize) {
        self.discard(len);
    }

    fn discard(&mut self, count: usize) {
        self.start = self.start.saturating_add(count).min(self.end);
        if self.start == self.end {
            self.start = 0;
            self.end = 0;
        }
    }
}

/// Whether `frame` ends in the CRC-16 of the bytes before it.
fn frame_is_valid(frame: &[u8]) -> bool {
    let Some((body, fecf)) = frame.split_at_checked(frame.len().saturating_sub(TRAILER_LEN)) else {
        return false;
    };
    matches!(fecf, [a, b] if crc16(body) == u16::from_be_bytes([*a, *b]))
}

/// The bytes between the header and the trailer of a whole TC frame.
#[must_use]
pub fn tc_frame_payload(frame: &[u8]) -> Option<&[u8]> {
    let end = frame.len().checked_sub(TRAILER_LEN)?;
    frame.get(HEADER_LEN..end)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)] // tests may panic
mod tests {
    use super::*;

    /// A TC frame as the GDS builds one: bypass flag, the SCID and VCID, CRC.
    fn frame(scid: u16, vcid: u8, payload: &[u8]) -> Vec<u8> {
        let length = u16::try_from(payload.len() + HEADER_LEN + TRAILER_LEN - 1).unwrap();
        let mut out = Vec::new();
        out.extend_from_slice(&(0x2000 | scid).to_be_bytes());
        out.extend_from_slice(&((u16::from(vcid) << 10) | length).to_be_bytes());
        out.push(0);
        out.extend_from_slice(payload);
        out.extend_from_slice(&crc16(&out).to_be_bytes());
        out
    }

    fn detect(detector: &mut TcFrameDetector, bytes: &[u8]) -> Vec<Step> {
        let mut steps = Vec::new();
        let mut rest = bytes;
        loop {
            let taken = detector.feed(rest);
            rest = &rest[taken..];
            loop {
                match detector.step() {
                    Step::Frame(len) => {
                        steps.push(Step::Frame(len));
                        detector.consume(len);
                    }
                    Step::NeedMore => break,
                    other => steps.push(other),
                }
            }
            if rest.is_empty() {
                return steps;
            }
        }
    }

    #[test]
    fn a_frame_with_no_payload_is_the_shortest_valid_frame() {
        let bytes = frame(0x44, 1, &[]);
        assert_eq!(bytes.len(), 7);
        assert_eq!(
            detect(&mut TcFrameDetector::new(), &bytes),
            [Step::Frame(7)]
        );
    }

    #[test]
    fn a_valid_frame_is_found() {
        let bytes = frame(0x44, 1, &[1, 2, 3]);
        assert_eq!(
            detect(&mut TcFrameDetector::new(), &bytes),
            [Step::Frame(bytes.len())]
        );
    }

    #[test]
    fn any_scid_and_vcid_is_accepted() {
        for (scid, vcid) in [(0, 0), (0x44, 1), (0x3FF, 63), (0x123, 7)] {
            let bytes = frame(scid, vcid, &[9; 10]);
            assert_eq!(
                detect(&mut TcFrameDetector::new(), &bytes),
                [Step::Frame(bytes.len())]
            );
        }
    }

    #[test]
    fn junk_before_a_frame_is_discarded_silently() {
        let bytes = [&[0xFF, 0x00, 0x11, 0x13][..], &frame(0x44, 1, &[5; 4])].concat();
        assert_eq!(
            detect(&mut TcFrameDetector::new(), &bytes),
            [Step::Frame(bytes.len() - 4)]
        );
    }

    #[test]
    fn a_frame_with_a_bad_crc_is_discarded_silently() {
        let mut bytes = frame(0x44, 1, &[5; 4]);
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        assert!(detect(&mut TcFrameDetector::new(), &bytes).is_empty());
    }

    #[test]
    fn a_frame_split_across_pushes_is_found() {
        let bytes = frame(0x44, 1, &[7; 40]);
        let mut detector = TcFrameDetector::new();
        let mut steps = Vec::new();
        for chunk in bytes.chunks(7) {
            steps.extend(detect(&mut detector, chunk));
        }
        assert_eq!(steps, [Step::Frame(bytes.len())]);
    }

    #[test]
    fn back_to_back_frames_are_both_found() {
        let one = frame(0x44, 1, &[1; 20]);
        let two = frame(0x44, 1, &[2; 30]);
        let steps = detect(
            &mut TcFrameDetector::new(),
            &[one.clone(), two.clone()].concat(),
        );
        assert_eq!(steps, [Step::Frame(one.len()), Step::Frame(two.len())]);
    }

    #[test]
    fn a_header_claiming_more_than_248_bytes_is_reported() {
        let mut bytes = frame(0x44, 1, &[0; 241]); // 248 bytes: the limit
        assert_eq!(
            detect(&mut TcFrameDetector::new(), &bytes),
            [Step::Frame(248)]
        );
        bytes = frame(0x44, 1, &[0; 242]); // 249 bytes
        let steps = detect(&mut TcFrameDetector::new(), &bytes);
        assert_eq!(steps.first(), Some(&Step::Oversize(249)));
    }

    #[test]
    fn a_complete_frame_waits_until_it_is_consumed() {
        let bytes = frame(0x44, 1, &[3; 5]);
        let mut detector = TcFrameDetector::new();
        detector.feed(&bytes);
        assert_eq!(detector.step(), Step::Frame(bytes.len()));
        assert_eq!(detector.step(), Step::Frame(bytes.len()));
        assert_eq!(detector.frame(bytes.len()), &bytes[..]);
        detector.consume(bytes.len());
        assert_eq!(detector.step(), Step::NeedMore);
    }

    #[test]
    fn feeding_stops_when_the_buffer_is_full() {
        let mut detector = TcFrameDetector::new();
        assert_eq!(detector.feed(&[0x55; TC_RING_LEN + 10]), TC_RING_LEN);
        assert_eq!(detector.free(), 0);
    }

    #[test]
    fn the_payload_is_what_sits_between_header_and_trailer() {
        let bytes = frame(0x44, 1, &[8, 9]);
        assert_eq!(tc_frame_payload(&bytes), Some(&[8, 9][..]));
    }

    #[test]
    fn the_recorded_gds_commands_are_found() {
        let recorded = include_bytes!("../../../research/bench/gds-session/tc-from-gds.bin");
        let steps = detect(&mut TcFrameDetector::new(), recorded);
        assert_eq!(steps.len(), 9);
    }
}
