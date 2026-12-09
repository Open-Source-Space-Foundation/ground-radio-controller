//! Big-endian reading and writing that cannot overrun a buffer.

/// Appends big-endian values to a fixed buffer. A write that does not fit
/// leaves the writer failed, and `finish` then returns `None`.
pub(crate) struct Writer<'a> {
    out: &'a mut [u8],
    len: usize,
    ok: bool,
}

impl<'a> Writer<'a> {
    pub(crate) fn new(out: &'a mut [u8]) -> Self {
        Self {
            out,
            len: 0,
            ok: true,
        }
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        let end = self.len.saturating_add(bytes.len());
        match self.out.get_mut(self.len..end) {
            Some(dst) if self.ok => {
                dst.copy_from_slice(bytes);
                self.len = end;
            }
            _ => self.ok = false,
        }
    }

    pub(crate) fn u8(&mut self, value: u8) {
        self.bytes(&[value]);
    }

    pub(crate) fn u16(&mut self, value: u16) {
        self.bytes(&value.to_be_bytes());
    }

    pub(crate) fn u32(&mut self, value: u32) {
        self.bytes(&value.to_be_bytes());
    }

    pub(crate) fn u64(&mut self, value: u64) {
        self.bytes(&value.to_be_bytes());
    }

    pub(crate) fn i8(&mut self, value: i8) {
        self.bytes(&value.to_be_bytes());
    }

    pub(crate) fn i16(&mut self, value: i16) {
        self.bytes(&value.to_be_bytes());
    }

    pub(crate) fn i32(&mut self, value: i32) {
        self.bytes(&value.to_be_bytes());
    }

    /// Writes an F Prime string: a 2-byte big-endian length (`FwSizeStoreType`)
    /// followed by at most `max_len` UTF-8 bytes, without a null terminator.
    pub(crate) fn string(&mut self, value: &str, max_len: usize) {
        let mut len = value.len().min(max_len);
        while len > 0 && !value.is_char_boundary(len) {
            len = len.saturating_sub(1);
        }
        let Ok(wire_len) = u16::try_from(len) else {
            self.ok = false;
            return;
        };
        let Some(bytes) = value.as_bytes().get(..len) else {
            self.ok = false;
            return;
        };
        self.u16(wire_len);
        self.bytes(bytes);
    }

    /// The number of bytes written, or `None` if anything did not fit.
    pub(crate) fn finish(self) -> Option<usize> {
        self.ok.then_some(self.len)
    }
}

/// Reads big-endian values from a slice.
pub(crate) struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) const fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        let (head, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(*head)
    }

    pub(crate) fn u16(&mut self) -> Option<u16> {
        let (head, rest) = self.rest.split_first_chunk::<2>()?;
        self.rest = rest;
        Some(u16::from_be_bytes(*head))
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        let (head, rest) = self.rest.split_first_chunk::<4>()?;
        self.rest = rest;
        Some(u32::from_be_bytes(*head))
    }

    /// How many bytes are left.
    pub(crate) const fn remaining(&self) -> usize {
        self.rest.len()
    }
}
