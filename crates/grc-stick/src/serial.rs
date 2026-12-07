//! The USB serial string: the chip id as upper-case hex digits. The bench and
//! the GDS find a stick by it, and the bootloader key is its last 8 digits.

/// Room for a serial string: up to 16 bytes of chip id.
pub type SerialBuf = [u8; 32];

/// Writes `id` as hex digits into `out` and returns them as text. An id
/// longer than 16 bytes is cut.
pub fn serial_from_bytes<'a>(id: &[u8], out: &'a mut SerialBuf) -> &'a str {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut len = 0_usize;
    for &byte in id.iter().take(out.len() / 2) {
        let hi = DIGITS.get(usize::from(byte >> 4)).copied().unwrap_or(b'0');
        let lo = DIGITS.get(usize::from(byte & 0xF)).copied().unwrap_or(b'0');
        if let Some(pair) = out.get_mut(len..len.saturating_add(2)) {
            pair.copy_from_slice(&[hi, lo]);
        }
        len = len.saturating_add(2);
    }
    out.get(..len)
        .and_then(|digits| core::str::from_utf8(digits).ok())
        .unwrap_or("")
}

/// The chip id of an STM32 as Zephyr's `hwinfo_get_device_id` returns it: the
/// 96-bit UID with the bytes in the reverse of the register order. The v3's
/// serial string and bootloader key follow it, so the host finds the stick as
/// before.
#[must_use]
pub fn stm32_chip_id(uid: &[u8; 12]) -> [u8; 12] {
    let mut id = *uid;
    id.reverse();
    id
}

/// The last 8 bytes of a chip id, big-endian: what `key_from_chip_id` takes.
/// An id shorter than 8 bytes gives 0, a key the bootloader never accepts.
#[must_use]
pub fn low_u64(id: &[u8]) -> u64 {
    id.last_chunk::<8>()
        .map_or(0, |bytes| u64::from_be_bytes(*bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_serial_is_the_chip_id_in_upper_case_hex() {
        let mut buf = [0; 32];
        assert_eq!(
            serial_from_bytes(&0x2978_79DC_695E_88EE_u64.to_be_bytes(), &mut buf),
            "297879DC695E88EE"
        );
    }

    #[test]
    fn a_96_bit_id_gives_24_digits() {
        let mut buf = [0; 32];
        let id = [
            0x20, 0x37, 0x34, 0x57, 0x48, 0x45, 0x50, 0x06, 0x00, 0x3B, 0x00, 0x27,
        ];
        assert_eq!(serial_from_bytes(&id, &mut buf), "2037345748455006003B0027");
    }

    #[test]
    fn an_stm32_uid_reads_as_the_serial_the_zephyr_stick_shows() {
        // The registers UID[0..3] hold 0x003B0027, 0x48455006, 0x20373457.
        let uid = [
            0x27, 0x00, 0x3B, 0x00, 0x06, 0x50, 0x45, 0x48, 0x57, 0x34, 0x37, 0x20,
        ];
        let mut buf = [0; 32];
        assert_eq!(
            serial_from_bytes(&stm32_chip_id(&uid), &mut buf),
            "2037345748455006003B0027"
        );
    }

    #[test]
    fn the_key_is_the_last_four_bytes_of_the_id() {
        let id = [1, 2, 3, 4, 5, 6, 7, 8, 9, 0x00, 0x3B, 0x00, 0x27];
        assert_eq!(low_u64(&id) & 0xFFFF_FFFF, 0x003B_0027);
        assert_eq!(low_u64(&[1, 2, 3]), 0);
    }

    #[test]
    fn an_id_longer_than_the_buffer_is_cut() {
        let mut buf = [0; 32];
        assert_eq!(serial_from_bytes(&[0xAB; 20], &mut buf).len(), 32);
    }
}
