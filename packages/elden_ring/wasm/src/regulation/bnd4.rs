//! BND4 binders (SoulsFormatsNEXT `BND4.cs`, `BinderFileHeader.cs`,
//! `BinderHashTable.cs`, `Binder.cs`).
//!
//! Header (0x40 bytes, endianness from byte 0x09):
//! `BND4`, unk04 (bool), unk05 (bool), 0, 0, 0, big-endian (bool),
//! NOT bit-big-endian (bool), 0, file count (i32), 0x40 (i64), version
//! (8-byte fixed string), file header size (i64), headers end (i64), unicode
//! (bool), format (u8, bit-reversed unless bit-big-endian), extended (u8:
//! 0, 1, 4 or 0x80), 0, i32 0, hash table offset (i64; 0 unless extended 4).
//!
//! File header: flags (u8), 3 zero bytes, i32 -1, compressed size (i64),
//! [uncompressed size (i64) if format has Compression], data offset (i64 if
//! LongOffsets else u32), [id (i32) if IDs], [name offset (u32) if Names1 or
//! Names2], [id (i32) + i32 0 if format is exactly Names1].

use super::Error;
use super::bytes::{Reader, Writer, to_u32};
use super::dcx::{self, Compression};

const WHAT: &str = "BND4";

const F_BIG_ENDIAN: u8 = 0b0000_0001;
const F_IDS: u8 = 0b0000_0010;
const F_NAMES1: u8 = 0b0000_0100;
const F_NAMES2: u8 = 0b0000_1000;
const F_LONG_OFFSETS: u8 = 0b0001_0000;
const F_COMPRESSION: u8 = 0b0010_0000;
const F_FLAG6: u8 = 0b0100_0000;

/// The binder's header fields, kept so a decoded binder is written back with
/// the same header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bnd4Header {
    /// Eight bytes at 0x18. In Elden Ring's regulation, the regulation
    /// version in ASCII digits (e.g. `11730034` for 1.17.3).
    pub version: [u8; 8],
    pub unk04: bool,
    pub unk05: bool,
    /// Integers are big-endian.
    pub big_endian: bool,
    /// Format and file-flag bytes are stored with their bits in MSB-first order.
    pub bit_big_endian: bool,
    /// File names are UTF-16 (else Shift-JIS; only its ASCII subset is supported).
    pub unicode: bool,
    /// The format byte exactly as stored; [`Bnd4Header::format`] decodes it.
    /// Kept raw because SoulsFormats' read and write bit orders differ in one
    /// corner case.
    pub raw_format: u8,
    /// 4 means a path hash table follows the names.
    pub extended: u8,
}

impl Default for Bnd4Header {
    /// SoulsFormatsNEXT's `new BND4()`: IDs, both name flags and per-file
    /// sizes, UTF-16 names, a hash table, little-endian.
    fn default() -> Self {
        let format = F_IDS | F_NAMES1 | F_NAMES2 | F_COMPRESSION;
        Self {
            version: *b"00000000",
            unk04: false,
            unk05: false,
            big_endian: false,
            bit_big_endian: false,
            unicode: true,
            raw_format: write_format_byte(false, format),
            extended: 4,
        }
    }
}

impl Bnd4Header {
    /// The format byte with its bits in the canonical order (`0x02` IDs,
    /// `0x04`/`0x08` names, `0x10` long offsets, `0x20` per-file sizes).
    pub fn format(&self) -> u8 {
        read_format_byte(self.bit_big_endian, self.raw_format)
    }
}

/// One file of the binder, with its bytes (decompressed if it was compressed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RawFile {
    pub raw_flags: u8,
    pub id: i32,
    pub name: String,
    pub compression: Option<Compression>,
    pub bytes: Vec<u8>,
}

fn reverse_bits(b: u8) -> u8 {
    b.reverse_bits()
}

fn read_format_byte(bit_big_endian: bool, raw: u8) -> u8 {
    let reverse = bit_big_endian || (raw & 1 != 0 && raw & 0x80 == 0);
    if reverse { raw } else { reverse_bits(raw) }
}

fn write_format_byte(bit_big_endian: bool, format: u8) -> u8 {
    let reverse = bit_big_endian || (format & F_BIG_ENDIAN != 0 && format & F_FLAG6 != 0);
    if reverse {
        format
    } else {
        reverse_bits(format)
    }
}

/// Canonical file flag bit 0: the file's bytes are a DCX envelope.
const FILE_COMPRESSED: u8 = 0b0000_0001;
/// Canonical file flag bit 1, which SoulsFormats sets on new files.
pub(crate) const FILE_FLAG1: u8 = 0b0000_0010;

pub(crate) fn file_flags_raw(bit_big_endian: bool, flags: u8) -> u8 {
    if bit_big_endian {
        flags
    } else {
        reverse_bits(flags)
    }
}

fn file_header_size(format: u8) -> usize {
    0x10 + if format & F_LONG_OFFSETS != 0 { 8 } else { 4 }
        + if format & F_COMPRESSION != 0 { 8 } else { 0 }
        + if format & F_IDS != 0 { 4 } else { 0 }
        + if format & (F_NAMES1 | F_NAMES2) != 0 {
            4
        } else {
            0
        }
        + if format == F_NAMES1 { 8 } else { 0 }
}

pub(crate) fn read(data: &[u8]) -> Result<(Bnd4Header, Vec<RawFile>), Error> {
    let mut r = Reader::new(data, false, WHAT);
    r.expect(0, b"BND4")?;
    let unk04 = bool_at(&r, 0x04)?;
    let unk05 = bool_at(&r, 0x05)?;
    r.expect(0x06, &[0, 0, 0])?;
    let big_endian = bool_at(&r, 0x09)?;
    let bit_big_endian = !bool_at(&r, 0x0A)?;
    r.expect(0x0B, &[0])?;
    r.big_endian = big_endian;
    let file_count = usize::try_from(r.i32(0x0C)?)
        .map_err(|_| Error::format(WHAT, "negative file count".into()))?;
    if r.u64(0x10)? != 0x40 {
        return Err(Error::format(WHAT, "header size is not 0x40".into()));
    }
    let mut version = [0; 8];
    version.copy_from_slice(r.bytes(0x18, 8)?);
    let header_size = r.u64(0x20)?;
    let unicode = bool_at(&r, 0x30)?;
    let raw_format = r.u8(0x31)?;
    let format = read_format_byte(bit_big_endian, raw_format);
    let extended = r.u8(0x32)?;
    if ![0, 1, 4, 0x80].contains(&extended) {
        return Err(Error::format(
            WHAT,
            format!("unknown extended value 0x{extended:X}"),
        ));
    }
    r.expect(0x33, &[0, 0, 0, 0, 0])?;
    if header_size != file_header_size(format) as u64 {
        return Err(Error::format(
            WHAT,
            format!("file header size 0x{header_size:X} does not match format 0x{format:02X}"),
        ));
    }

    let mut files = Vec::with_capacity(file_count.min(data.len() / 0x14));
    let mut at = 0x40;
    for _ in 0..file_count {
        let raw_flags = r.u8(at)?;
        r.expect(at + 1, &[0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF])?;
        let compressed_size = r.usize64(at + 8)?;
        at += 0x10;
        if format & F_COMPRESSION != 0 {
            at += 8; // uncompressed size: implied by the data
        }
        let data_offset = if format & F_LONG_OFFSETS != 0 {
            at += 8;
            r.usize64(at - 8)?
        } else {
            at += 4;
            r.u32(at - 4)? as usize
        };
        let mut id = -1;
        if format & F_IDS != 0 {
            id = r.i32(at)?;
            at += 4;
        }
        let mut name = String::new();
        if format & (F_NAMES1 | F_NAMES2) != 0 {
            let name_offset = r.u32(at)? as usize;
            at += 4;
            name = if unicode {
                String::from_utf16(&r.utf16(name_offset)?)
                    .map_err(|_| Error::format(WHAT, "file name is not valid UTF-16".into()))?
            } else {
                ascii_name(r.cstr(name_offset)?)?
            };
        }
        if format == F_NAMES1 {
            id = r.i32(at)?;
            at += 8;
        }
        let stored = r.bytes(data_offset, compressed_size)?;
        let (compression, bytes) =
            if read_file_flags(bit_big_endian, raw_flags) & FILE_COMPRESSED != 0 {
                let (c, b) = dcx::decompress(stored)?;
                (Some(c), b)
            } else {
                (None, stored.to_vec())
            };
        files.push(RawFile {
            raw_flags,
            id,
            name,
            compression,
            bytes,
        });
    }

    let header = Bnd4Header {
        version,
        unk04,
        unk05,
        big_endian,
        bit_big_endian,
        unicode,
        raw_format,
        extended,
    };
    Ok((header, files))
}

fn bool_at(r: &Reader, offset: usize) -> Result<bool, Error> {
    match r.u8(offset)? {
        0 => Ok(false),
        1 => Ok(true),
        v => Err(Error::format(
            WHAT,
            format!("byte 0x{v:X} at 0x{offset:X} is not a boolean"),
        )),
    }
}

fn read_file_flags(bit_big_endian: bool, raw: u8) -> u8 {
    if bit_big_endian {
        raw
    } else {
        reverse_bits(raw)
    }
}

fn ascii_name(bytes: &[u8]) -> Result<String, Error> {
    if bytes.is_ascii() {
        Ok(String::from_utf8(bytes.to_vec()).expect("ASCII is UTF-8"))
    } else {
        Err(Error::Unsupported("non-ASCII Shift-JIS file name".into()))
    }
}

/// SoulsFormatsNEXT `HashHelper.FromPathHash`: lower-case, `\` to `/`, a
/// leading `/`, then `h = h * 37 + c` over UTF-16 code units.
fn path_hash(name: &str) -> u32 {
    let mut text: String = name
        .chars()
        .map(|c| {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(l), None) => l,
                _ => c,
            }
        })
        .map(|c| if c == '\\' { '/' } else { c })
        .collect();
    if !text.starts_with('/') {
        text.insert(0, '/');
    }
    text.encode_utf16()
        .fold(0u32, |h, c| h.wrapping_mul(37).wrapping_add(c as u32))
}

fn is_prime(n: u32) -> bool {
    if n < 2 {
        return false;
    }
    if n.is_multiple_of(2) {
        return n == 2;
    }
    let mut i = 3u32;
    while i.saturating_mul(i) <= n {
        if n.is_multiple_of(i) {
            return false;
        }
        i += 2;
    }
    true
}

pub(crate) fn write(header: &Bnd4Header, files: &[RawFile]) -> Result<Vec<u8>, Error> {
    let format = header.format();
    let mut w = Writer::new(header.big_endian);
    w.bytes(b"BND4");
    w.u8(header.unk04 as u8);
    w.u8(header.unk05 as u8);
    w.zeros(3);
    w.u8(header.big_endian as u8);
    w.u8(!header.bit_big_endian as u8);
    w.u8(0);
    w.u32(to_u32(files.len(), WHAT, "file count")?);
    w.u64(0x40);
    w.bytes(&header.version);
    w.u64(file_header_size(format) as u64);
    let headers_end_at = w.pos();
    w.u64(0);
    w.u8(header.unicode as u8);
    w.u8(header.raw_format);
    w.u8(header.extended);
    w.zeros(5);
    let hash_table_at = w.pos();
    w.u64(0);

    // Compress first so the header can be written in one pass.
    let stored: Vec<Vec<u8>> = files
        .iter()
        .map(|f| match &f.compression {
            Some(c)
                if read_file_flags(header.bit_big_endian, f.raw_flags) & FILE_COMPRESSED != 0 =>
            {
                dcx::compress(&f.bytes, c)
            }
            _ => Ok(f.bytes.clone()),
        })
        .collect::<Result<_, _>>()?;

    let mut slots = Vec::with_capacity(files.len());
    for (file, data) in files.iter().zip(&stored) {
        w.u8(file.raw_flags);
        w.zeros(3);
        w.i32(-1);
        w.u64(data.len() as u64);
        if format & F_COMPRESSION != 0 {
            w.u64(file.bytes.len() as u64);
        }
        let data_at = w.pos();
        if format & F_LONG_OFFSETS != 0 {
            w.u64(0)
        } else {
            w.u32(0)
        }
        if format & F_IDS != 0 {
            w.i32(file.id);
        }
        let name_at = w.pos();
        if format & (F_NAMES1 | F_NAMES2) != 0 {
            w.u32(0);
        }
        if format == F_NAMES1 {
            w.i32(file.id);
            w.i32(0);
        }
        slots.push((data_at, name_at));
    }

    if format & (F_NAMES1 | F_NAMES2) != 0 {
        for (file, &(_, name_at)) in files.iter().zip(&slots) {
            let at = to_u32(w.pos(), WHAT, "name offset")?;
            w.fill_u32(name_at, at);
            if header.unicode {
                w.utf16z(file.name.encode_utf16());
            } else {
                if !file.name.is_ascii() {
                    return Err(Error::Unsupported("non-ASCII Shift-JIS file name".into()));
                }
                w.bytes(file.name.as_bytes());
                w.u8(0);
            }
        }
    }

    if header.extended == 4 {
        w.pad(8);
        let at = w.pos() as u64;
        w.fill_u64(hash_table_at, at);
        write_hash_table(&mut w, files)?;
    }
    let end = w.pos() as u64;
    w.fill_u64(headers_end_at, end);

    for (data, &(data_at, _)) in stored.iter().zip(&slots) {
        if !data.is_empty() {
            w.pad(0x10);
        }
        if format & F_LONG_OFFSETS != 0 {
            let at = w.pos() as u64;
            w.fill_u64(data_at, at);
        } else {
            let at = to_u32(w.pos(), WHAT, "data offset")?;
            w.fill_u32(data_at, at);
        }
        w.bytes(data);
    }
    Ok(w.buf)
}

fn write_hash_table(w: &mut Writer, files: &[RawFile]) -> Result<(), Error> {
    let count = to_u32(files.len(), WHAT, "file count")?;
    let groups = (count / 7..=100_000)
        .find(|&p| is_prime(p))
        .ok_or_else(|| Error::TooLarge("BND4: too many files for a hash table".into()))?;
    let mut buckets: Vec<Vec<(u32, u32)>> = vec![Vec::new(); groups as usize];
    for (i, f) in files.iter().enumerate() {
        let h = path_hash(&f.name);
        buckets[(h % groups) as usize].push((h, i as u32));
    }
    let hashes_offset_at = w.pos();
    w.u64(0);
    w.u32(groups);
    w.bytes(&[0x10, 8, 8, 0]);
    let mut index = 0u32;
    for bucket in &mut buckets {
        bucket.sort_by_key(|&(h, _)| h);
        w.u32(bucket.len() as u32);
        w.u32(index);
        index += bucket.len() as u32;
    }
    let at = w.pos() as u64;
    w.fill_u64(hashes_offset_at, at);
    for bucket in &buckets {
        for &(h, i) in bucket {
            w.u32(h);
            w.u32(i);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_hash_matches_the_souls_formats_rule() {
        // "/a" -> ('/' * 37) + 'a'
        assert_eq!(path_hash("a"), 47 * 37 + 97);
        assert_eq!(path_hash("A"), path_hash("/a"));
        assert_eq!(path_hash("x\\Y"), path_hash("/x/y"));
    }

    #[test]
    fn format_byte_is_bit_reversed_in_little_bit_order() {
        let h = Bnd4Header::default();
        assert_eq!(h.raw_format, 0b0010_1110u8.reverse_bits());
        assert_eq!(h.format(), F_IDS | F_NAMES1 | F_NAMES2 | F_COMPRESSION);
    }

    #[test]
    fn every_layout_flag_round_trips() {
        for format in [
            F_IDS | F_NAMES1 | F_NAMES2 | F_COMPRESSION,
            F_IDS | F_NAMES1 | F_NAMES2 | F_LONG_OFFSETS,
            F_NAMES1,
            F_IDS,
        ] {
            for (big_endian, unicode, extended) in [(false, true, 4), (true, false, 0)] {
                let header = Bnd4Header {
                    big_endian,
                    unicode,
                    extended,
                    raw_format: write_format_byte(false, format),
                    ..Bnd4Header::default()
                };
                let has_names = format & (F_NAMES1 | F_NAMES2) != 0;
                let files: Vec<RawFile> = (0..3)
                    .map(|i| RawFile {
                        raw_flags: file_flags_raw(false, FILE_FLAG1),
                        id: if format & F_IDS != 0 || format == F_NAMES1 {
                            10 + i
                        } else {
                            -1
                        },
                        name: if has_names {
                            format!("dir\\f{i}.param")
                        } else {
                            String::new()
                        },
                        compression: None,
                        bytes: vec![i as u8; 5 + i as usize],
                    })
                    .collect();
                let bytes = write(&header, &files).unwrap();
                let (h2, f2) = read(&bytes).unwrap();
                assert_eq!(h2, header);
                assert_eq!(f2, files);
                assert_eq!(write(&h2, &f2).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn compressed_member_is_unwrapped_and_rewrapped() {
        let header = Bnd4Header::default();
        let files = vec![RawFile {
            raw_flags: file_flags_raw(false, FILE_FLAG1 | FILE_COMPRESSED),
            id: 0,
            name: "a.param".into(),
            compression: Some(Compression::Zstd { level: 3 }),
            bytes: b"hello hello hello hello".to_vec(),
        }];
        let bytes = write(&header, &files).unwrap();
        let (_, f2) = read(&bytes).unwrap();
        assert_eq!(f2, files);
    }
}
