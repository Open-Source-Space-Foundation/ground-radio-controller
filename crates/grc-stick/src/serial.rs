//! The chip id, and what the stick derives from it: the USB serial string (the
//! id as upper-case hex digits, which the bench and the GDS find a stick by)
//! and the bootloader key (its last four bytes, so the last 8 digits). One
//! type owns both rules for every board.

/// Room for a serial string: up to 16 bytes of chip id.
pub type SerialBuf = [u8; 32];

/// Writes `id` as hex digits into `out` and returns them as text. An id
/// longer than 16 bytes is cut.
fn serial_from_bytes<'a>(id: &[u8], out: &'a mut SerialBuf) -> &'a str {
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

/// A chip's unique id, as the host sees it: up to 16 bytes, most significant
/// first.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChipId {
    bytes: [u8; 16],
    len: usize,
}

impl ChipId {
    /// An id of up to 16 bytes. A longer one keeps its last 16, so the
    /// bootloader key is still taken from the id's real last four bytes.
    #[must_use]
    pub fn from_bytes(id: &[u8]) -> Self {
        let mut bytes = [0; 16];
        let len = id.len().min(bytes.len());
        let tail = id.get(id.len().saturating_sub(len)..);
        if let (Some(dst), Some(src)) = (bytes.get_mut(..len), tail) {
            dst.copy_from_slice(src);
        }
        Self { bytes, len }
    }

    /// The RP2350's 64-bit OTP chip id.
    #[must_use]
    pub fn from_u64(id: u64) -> Self {
        Self::from_bytes(&id.to_be_bytes())
    }

    /// An STM32's 96-bit UID as Zephyr's `hwinfo_get_device_id` returns it:
    /// the bytes in the reverse of the register order. The v3's serial and key
    /// follow it, so the host finds the stick as before.
    #[must_use]
    pub fn from_stm32_uid(uid: &[u8; 12]) -> Self {
        let mut id = *uid;
        id.reverse();
        Self::from_bytes(&id)
    }

    /// The id's bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or(&[])
    }

    /// The USB serial string, written into `out`.
    pub fn serial<'a>(&self, out: &'a mut SerialBuf) -> &'a str {
        serial_from_bytes(self.as_bytes(), out)
    }

    /// The bootloader key: the last four bytes, big-endian. An id shorter than
    /// four bytes gives 0, a key the bootloader never accepts.
    #[must_use]
    pub fn key(&self) -> u32 {
        self.as_bytes()
            .last_chunk::<4>()
            .map_or(0, |bytes| u32::from_be_bytes(*bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn serial(id: &ChipId) -> std::string::String {
        let mut buf = [0; 32];
        id.serial(&mut buf).into()
    }

    #[test]
    fn the_serial_is_the_chip_id_in_upper_case_hex() {
        let id = ChipId::from_u64(0x2978_79DC_695E_88EE);
        assert_eq!(serial(&id), "297879DC695E88EE");
    }

    #[test]
    fn a_96_bit_id_gives_24_digits() {
        let id = ChipId::from_bytes(&[
            0x20, 0x37, 0x34, 0x57, 0x48, 0x45, 0x50, 0x06, 0x00, 0x3B, 0x00, 0x27,
        ]);
        assert_eq!(serial(&id), "2037345748455006003B0027");
    }

    #[test]
    fn an_stm32_uid_reads_as_the_serial_the_zephyr_stick_shows() {
        // The registers UID[0..3] hold 0x003B0027, 0x48455006, 0x20373457.
        let uid = [
            0x27, 0x00, 0x3B, 0x00, 0x06, 0x50, 0x45, 0x48, 0x57, 0x34, 0x37, 0x20,
        ];
        assert_eq!(
            serial(&ChipId::from_stm32_uid(&uid)),
            "2037345748455006003B0027"
        );
    }

    #[test]
    fn the_key_is_the_last_four_bytes_of_the_id() {
        assert_eq!(ChipId::from_u64(0x2978_79DC_695E_88EE).key(), 0x695E_88EE);
        let long = ChipId::from_bytes(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 0x00, 0x3B, 0x00, 0x27]);
        assert_eq!(long.key(), 0x003B_0027);
    }

    #[test]
    fn an_id_too_short_for_a_key_gives_the_key_nothing_accepts() {
        assert_eq!(ChipId::from_bytes(&[1, 2, 3]).key(), 0);
    }

    #[test]
    fn an_id_longer_than_16_bytes_keeps_its_last_16() {
        let long: std::vec::Vec<u8> = (0..20).collect();
        let id = ChipId::from_bytes(&long);
        assert_eq!(id.as_bytes(), (4..20).collect::<std::vec::Vec<u8>>());
    }

    #[test]
    fn an_id_longer_than_16_bytes_keeps_its_key() {
        let long: std::vec::Vec<u8> = (0..20).collect();
        assert_eq!(ChipId::from_bytes(&long).key(), 0x1011_1213);
    }
}
