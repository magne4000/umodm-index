//! Bounds-checked, endian-aware random-access reading and an append-only
//! writer with back-patching, the two primitives every format here uses.

use super::Error;

/// Reads fixed-size values at absolute offsets of a byte slice.
#[derive(Clone, Copy)]
pub(crate) struct Reader<'a> {
    pub data: &'a [u8],
    pub big_endian: bool,
    /// Names the structure being read, for error messages.
    pub what: &'static str,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8], big_endian: bool, what: &'static str) -> Self {
        Self {
            data,
            big_endian,
            what,
        }
    }

    pub fn bytes(&self, offset: usize, len: usize) -> Result<&'a [u8], Error> {
        offset
            .checked_add(len)
            .and_then(|end| self.data.get(offset..end))
            .ok_or_else(|| {
                Error::format(
                    self.what,
                    format!(
                        "{len} bytes at 0x{offset:X} run past the end (0x{:X})",
                        self.data.len()
                    ),
                )
            })
    }

    fn array<const N: usize>(&self, offset: usize) -> Result<[u8; N], Error> {
        let mut out = [0; N];
        out.copy_from_slice(self.bytes(offset, N)?);
        Ok(out)
    }

    pub fn u8(&self, offset: usize) -> Result<u8, Error> {
        Ok(self.array::<1>(offset)?[0])
    }

    pub fn u16(&self, offset: usize) -> Result<u16, Error> {
        let b = self.array(offset)?;
        Ok(if self.big_endian {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    }

    pub fn u32(&self, offset: usize) -> Result<u32, Error> {
        let b = self.array(offset)?;
        Ok(if self.big_endian {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    }

    pub fn i32(&self, offset: usize) -> Result<i32, Error> {
        Ok(self.u32(offset)? as i32)
    }

    pub fn u64(&self, offset: usize) -> Result<u64, Error> {
        let b = self.array(offset)?;
        Ok(if self.big_endian {
            u64::from_be_bytes(b)
        } else {
            u64::from_le_bytes(b)
        })
    }

    /// A 64-bit offset or size that must fit the address space.
    pub fn usize64(&self, offset: usize) -> Result<usize, Error> {
        let v = self.u64(offset)?;
        usize::try_from(v).map_err(|_| {
            Error::format(
                self.what,
                format!("value 0x{v:X} at 0x{offset:X} is too large"),
            )
        })
    }

    pub fn expect(&self, offset: usize, expected: &[u8]) -> Result<(), Error> {
        let got = self.bytes(offset, expected.len())?;
        if got == expected {
            Ok(())
        } else {
            Err(Error::format(
                self.what,
                format!("expected {expected:02X?} at 0x{offset:X}, found {got:02X?}"),
            ))
        }
    }

    pub fn expect_u32(&self, offset: usize, expected: u32) -> Result<(), Error> {
        let got = self.u32(offset)?;
        if got == expected {
            Ok(())
        } else {
            Err(Error::format(
                self.what,
                format!("expected 0x{expected:X} at 0x{offset:X}, found 0x{got:X}"),
            ))
        }
    }

    /// Bytes from `offset` up to (not including) the first NUL byte.
    pub fn cstr(&self, offset: usize) -> Result<&'a [u8], Error> {
        let tail = self.data.get(offset..).ok_or_else(|| {
            Error::format(
                self.what,
                format!("string offset 0x{offset:X} is past the end"),
            )
        })?;
        let len = tail.iter().position(|&b| b == 0).ok_or_else(|| {
            Error::format(
                self.what,
                format!("string at 0x{offset:X} has no terminator"),
            )
        })?;
        Ok(&tail[..len])
    }

    /// UTF-16 code units from `offset` up to the first NUL unit.
    pub fn utf16(&self, offset: usize) -> Result<Vec<u16>, Error> {
        let mut units = Vec::new();
        let mut at = offset;
        loop {
            let unit = self.u16(at)?;
            if unit == 0 {
                return Ok(units);
            }
            units.push(unit);
            at += 2;
        }
    }
}

/// Appends values to a byte vector; reserved slots are filled in later.
pub(crate) struct Writer {
    pub buf: Vec<u8>,
    pub big_endian: bool,
}

impl Writer {
    pub fn new(big_endian: bool) -> Self {
        Self {
            buf: Vec::new(),
            big_endian,
        }
    }

    pub fn pos(&self) -> usize {
        self.buf.len()
    }

    pub fn bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }

    pub fn zeros(&mut self, n: usize) {
        self.buf.resize(self.buf.len() + n, 0);
    }

    pub fn pad(&mut self, align: usize) {
        let rem = self.buf.len() % align;
        if rem != 0 {
            self.zeros(align - rem);
        }
    }

    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn u16(&mut self, v: u16) {
        let b = if self.big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        self.bytes(&b);
    }

    pub fn u32(&mut self, v: u32) {
        let b = if self.big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        self.bytes(&b);
    }

    pub fn i32(&mut self, v: i32) {
        self.u32(v as u32);
    }

    pub fn u64(&mut self, v: u64) {
        let b = if self.big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        self.bytes(&b);
    }

    pub fn utf16z(&mut self, units: impl IntoIterator<Item = u16>) {
        for unit in units {
            self.u16(unit);
        }
        self.u16(0);
    }

    pub fn fill_u16(&mut self, at: usize, v: u16) {
        let b = if self.big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        self.buf[at..at + 2].copy_from_slice(&b);
    }

    pub fn fill_u32(&mut self, at: usize, v: u32) {
        let b = if self.big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        self.buf[at..at + 4].copy_from_slice(&b);
    }

    pub fn fill_u64(&mut self, at: usize, v: u64) {
        let b = if self.big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        self.buf[at..at + 8].copy_from_slice(&b);
    }
}

/// Narrows a size or offset to a 32-bit field, or names what overflowed.
pub(crate) fn to_u32(v: usize, what: &'static str, field: &str) -> Result<u32, Error> {
    u32::try_from(v)
        .map_err(|_| Error::TooLarge(format!("{what}: {field} 0x{v:X} exceeds 32 bits")))
}

/// Narrows a size or offset to a 16-bit field, or names what overflowed.
pub(crate) fn to_u16(v: usize, what: &'static str, field: &str) -> Result<u16, Error> {
    u16::try_from(v)
        .map_err(|_| Error::TooLarge(format!("{what}: {field} 0x{v:X} exceeds 16 bits")))
}
