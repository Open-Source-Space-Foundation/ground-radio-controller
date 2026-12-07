//! CRC-16/CCITT-FALSE: polynomial 0x1021, initial value 0xFFFF, no reflection,
//! no final XOR. It is the frame error control field of TC and TM frames.

/// One entry per byte value: the CRC of that byte alone, so a byte of input
/// costs a lookup instead of eight shifts (about 8 times faster on the stick).
const TABLE: [u16; 256] = {
    let mut table = [0_u16; 256];
    let mut byte = 0;
    while byte < 256 {
        // `byte` is below 256, so the cast cannot truncate; and `crc` is built
        // from it at compile time, where an out-of-range index is a build error.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::indexing_slicing,
            clippy::arithmetic_side_effects
        )]
        {
            let mut crc = (byte as u16) << 8;
            let mut bit = 0;
            while bit < 8 {
                crc = if crc & 0x8000 != 0 {
                    (crc << 1) ^ 0x1021
                } else {
                    crc << 1
                };
                bit += 1;
            }
            table[byte] = crc;
            byte += 1;
        }
    }
    table
};

/// The CRC-16 of `data`.
#[must_use]
#[cfg_attr(feature = "no-panic", no_panic::no_panic)]
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for byte in data {
        let [high, _] = crc.to_be_bytes();
        let index = usize::from(high ^ *byte);
        crc = (crc << 8) ^ TABLE.get(index).copied().unwrap_or(0);
    }
    crc
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)] // tests may panic
mod tests {
    use super::crc16;

    #[test]
    fn the_check_value_of_crc_16_ccitt_false() {
        assert_eq!(crc16(b"123456789"), 0x29B1);
    }

    #[test]
    fn an_empty_input_gives_the_initial_value() {
        assert_eq!(crc16(&[]), 0xFFFF);
    }

    #[test]
    fn a_recorded_gds_frame_checks_out() {
        // The first TC frame in research/bench/gds-session/tc-from-gds.bin.
        let frame = [
            0x20, 0x44, 0x04, 0x12, 0x00, 0x10, 0x00, 0xC0, 0x00, 0x00, 0x05, 0x00, 0x00, 0x01,
            0x00, 0x00, 0x00, 0xF2, 0xFE,
        ];
        let (body, fecf) = frame.split_at(frame.len() - 2);
        assert_eq!(crc16(body).to_be_bytes(), [fecf[0], fecf[1]]);
    }
}
