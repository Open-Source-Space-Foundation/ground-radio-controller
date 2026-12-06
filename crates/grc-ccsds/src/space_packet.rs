//! CCSDS space packets: the 6-byte primary header, and the command packets
//! the GDS sends.

/// Length of the space packet primary header.
pub(crate) const HEADER_LEN: usize = 6;

/// The fields of a space packet primary header the stick uses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpacePacketHeader {
    /// Application process ID, 11 bits.
    pub apid: u16,
    /// Packet sequence count, 14 bits.
    pub sequence: u16,
    /// Number of bytes after the header.
    pub data_len: usize,
}

impl SpacePacketHeader {
    /// The 6 header bytes of a telemetry packet that is not segmented.
    ///
    /// `apid` and `sequence` are masked to their widths. Returns `None` when
    /// `data_len` is 0 or more than a packet can carry (the length field is
    /// the data length minus one, in 16 bits).
    #[must_use]
    pub fn tm_bytes(&self) -> Option<[u8; HEADER_LEN]> {
        let length_token = u16::try_from(self.data_len.checked_sub(1)?).ok()?;
        let word0 = self.apid & 0x07FF; // version 0, type TM, no secondary header
        let word1 = 0xC000 | (self.sequence & 0x3FFF); // unsegmented
        let [a, b] = word0.to_be_bytes();
        let [c, d] = word1.to_be_bytes();
        let [e, f] = length_token.to_be_bytes();
        Some([a, b, c, d, e, f])
    }
}

/// A command space packet from the GDS.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TcPacket<'a> {
    /// Application process ID.
    pub apid: u16,
    /// Packet sequence count.
    pub sequence: u16,
    /// The bytes after the header.
    pub data: &'a [u8],
}

/// Parses one telecommand space packet that fills `bytes` exactly.
///
/// Returns `None` for anything else: a short buffer, version not 0, a
/// telemetry packet, or a length field that disagrees with `bytes`.
#[must_use]
pub fn parse_tc_packet(bytes: &[u8]) -> Option<TcPacket<'_>> {
    let (header, data) = bytes.split_at_checked(HEADER_LEN)?;
    let word0 = u16::from_be_bytes([*header.first()?, *header.get(1)?]);
    let word1 = u16::from_be_bytes([*header.get(2)?, *header.get(3)?]);
    let length_token = u16::from_be_bytes([*header.get(4)?, *header.get(5)?]);
    let version = word0 >> 13;
    let is_tc = word0 & 0x1000 != 0;
    if version != 0 || !is_tc {
        return None;
    }
    if data.len() != usize::from(length_token).checked_add(1)? {
        return None;
    }
    Some(TcPacket {
        apid: word0 & 0x07FF,
        sequence: word1 & 0x3FFF,
        data,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)] // tests may panic
mod tests {
    use super::*;

    #[test]
    fn a_tm_header_matches_the_recorded_stick_packet() {
        // The first packet in the recorded TM frame: APID 4, sequence 0x16, 68 data bytes.
        let header = SpacePacketHeader {
            apid: 4,
            sequence: 0x16,
            data_len: 0x43,
        };
        assert_eq!(
            header.tm_bytes().unwrap(),
            [0x00, 0x04, 0xC0, 0x16, 0x00, 0x42]
        );
    }

    #[test]
    fn an_empty_or_oversize_data_field_has_no_header() {
        assert!(
            SpacePacketHeader {
                apid: 1,
                sequence: 0,
                data_len: 0
            }
            .tm_bytes()
            .is_none()
        );
        assert!(
            SpacePacketHeader {
                apid: 1,
                sequence: 0,
                data_len: 65_537
            }
            .tm_bytes()
            .is_none()
        );
    }

    #[test]
    fn a_command_packet_parses() {
        let packet = [0x10, 0x00, 0xC0, 0x05, 0x00, 0x05, 0, 0, 1, 0, 0, 0];
        let parsed = parse_tc_packet(&packet).unwrap();
        assert_eq!((parsed.apid, parsed.sequence), (0, 5));
        assert_eq!(parsed.data, &packet[6..]);
    }

    #[test]
    fn a_packet_with_the_wrong_length_does_not_parse() {
        let packet = [0x10, 0x00, 0xC0, 0x00, 0x00, 0x09, 0, 0, 1];
        assert!(parse_tc_packet(&packet).is_none());
    }

    #[test]
    fn a_packet_with_a_version_other_than_zero_is_not_a_command() {
        let packet = [0x30, 0x00, 0xC0, 0x00, 0x00, 0x00, 0];
        assert!(parse_tc_packet(&packet).is_none());
    }

    #[test]
    fn a_telemetry_packet_is_not_a_command() {
        let packet = [0x00, 0x04, 0xC0, 0x00, 0x00, 0x00, 0];
        assert!(parse_tc_packet(&packet).is_none());
    }
}
