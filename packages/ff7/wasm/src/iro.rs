//! The `iro` container: 7th Heaven's archive for a Final Fantasy VII mod.
//!
//! Ported from gelnika's `ff7-mods` crate (`crates/ff7-mods/src/iro.rs`, MIT
//! OR Apache-2.0), which read the layout out of real archives:
//!
//! ```text
//! 0  "IROS"
//! 4  u32  version          0x00010002
//! 8  u32  flags
//! c  u32  directory offset
//!
//! at the directory:
//!    u32  entry count
//!    then, per entry:
//!      u16  record length, this field included
//!      u16  name length in bytes
//!      ...  the name, UTF-16LE, `\` separated
//!      u32  flags           0 stored plain, 2 LZMA
//!      u64  offset          from the archive's start
//!      u32  stored length
//! ```
//!
//! An LZMA entry is the one compression 7th Heaven's own packer writes
//! (`IrosArc.Create`): the plain length, the properties' length, the
//! properties and the coded stream, which [`decode`] turns into the file's
//! bytes. Its reader also takes flag 1 as LZS, which no packer of its writes;
//! that flag and every other is refused by name.
//!
//! umodm reads the archive for [`read_table`] range by range, so the table is
//! read again from the ranges on each call: the header, then the count, then
//! the records.

use core::fmt;

use crate::lzma;

/// The signature every IRO archive opens with.
const MAGIC: &[u8; 4] = b"IROS";

/// The one container version these archives use. Another is a layout nobody
/// has checked.
const VERSION: u32 = 0x0001_0002;

/// The entry flag of a file stored as it is.
const PLAIN: u32 = 0;

/// The entry flag 7th Heaven's packer writes on a file it compressed
/// (`IrosArc.FileFlags.CompressLZMA`).
const LZMA: u32 = 2;

/// The header's length.
const HEADER: u64 = 16;

/// The shortest record: its two lengths, an empty name, its flags, offset
/// and stored length.
const SHORTEST_RECORD: u64 = 4 + 16;

/// The bytes asked for per record still to read: generous, so most tables
/// come in one more read.
const RECORD_ESTIMATE: u64 = 256;

/// The fewest table bytes asked for at once. It holds the longest record a
/// `u16` length allows.
const LEAST_READ: u64 = 64 * 1024;

/// Why an archive's table or an entry cannot be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The archive does not open with `IROS`.
    NotAnIro,
    /// The header names a version other than 0x00010002.
    Version(u32),
    /// The archive ends before the part named.
    Truncated(&'static str),
    /// A record's length is shorter than its own fields.
    ShortRecord(u32),
    /// An entry carries flags other than 0 (plain) or 2 (LZMA).
    Flags(String, u32),
    /// An entry's stored bytes lie past the archive's end.
    PastEnd(String),
    /// An LZMA entry's stored bytes do not decode to its stated length.
    Undecodable(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotAnIro => write!(f, "this is not an IRO archive"),
            Error::Version(version) => {
                write!(f, "IRO version {version:#010x} is not supported")
            }
            Error::Truncated(what) => write!(
                f,
                "the IRO archive is damaged: unexpected end of file in {what}"
            ),
            Error::ShortRecord(index) => {
                write!(
                    f,
                    "the IRO archive is damaged: record {index} of its table is too short"
                )
            }
            Error::Flags(path, flags) => write!(
                f,
                "the compression of {path} is not supported (flags {flags:#x})"
            ),
            Error::PastEnd(path) => {
                write!(f, "the IRO archive is damaged: {path} is incomplete")
            }
            Error::Undecodable(path) => {
                write!(
                    f,
                    "the IRO archive is damaged: {path} cannot be decompressed"
                )
            }
        }
    }
}

/// One file of the archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its path, `\` turned into `/`.
    pub path: String,
    /// Where its stored bytes start.
    pub offset: u64,
    /// Its stored length.
    pub length: u64,
    /// Whether its stored bytes are LZMA, for [`decode`].
    pub encoded: bool,
}

/// What [`read_table`] needs next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Table {
    /// These ranges, each an offset and a length.
    Need(Vec<(u64, u64)>),
    /// The archive's files, in its order.
    Entries(Vec<Entry>),
}

/// Reads the table of an archive `size` bytes long out of `chunks`, each an
/// offset and the bytes read there, or asks for the range it needs next.
pub fn read_table(size: u64, chunks: &[(u64, &[u8])]) -> Result<Table, Error> {
    if size < MAGIC.len() as u64 {
        return Err(Error::NotAnIro);
    }
    let Some(header) = span(chunks, 0, HEADER.min(size)) else {
        return Ok(Table::Need(vec![(0, HEADER.min(size))]));
    };
    if !header.starts_with(MAGIC) {
        return Err(Error::NotAnIro);
    }
    if size < HEADER {
        return Err(Error::Truncated("its header"));
    }
    let version = u32_at(header, 4);
    if version != VERSION {
        return Err(Error::Version(version));
    }
    let directory = u64::from(u32_at(header, 12));
    if directory + 4 > size {
        return Err(Error::Truncated("its table's count"));
    }
    let Some(count) = span(chunks, directory, 4) else {
        return Ok(Table::Need(vec![(directory, 4)]));
    };
    let count = u32_at(count, 0);
    // Each record holds at least its fixed fields, so a count the archive
    // cannot hold is refused before anything is asked for.
    let first = directory + 4;
    if first + u64::from(count) * SHORTEST_RECORD > size {
        return Err(Error::Truncated("its table"));
    }
    let need = |at: u64, left: u32| {
        let length = (u64::from(left) * RECORD_ESTIMATE)
            .max(LEAST_READ)
            .min(size - at);
        Ok(Table::Need(vec![(at, length)]))
    };
    let mut entries = Vec::new();
    let mut at = first;
    for index in 0..count {
        let Some(head) = span(chunks, at, 4) else {
            return need(at, count - index);
        };
        let record = u64::from(u16_at(head, 0));
        let name = u64::from(u16_at(head, 2));
        if record < SHORTEST_RECORD + name {
            return Err(Error::ShortRecord(index));
        }
        if at + record > size {
            return Err(Error::Truncated("its table"));
        }
        let Some(bytes) = span(chunks, at, record) else {
            return need(at, count - index);
        };
        let (name, tail) = bytes[4..].split_at(name as usize);
        let path = utf16(name);
        let flags = u32_at(tail, 0);
        let offset = u64_at(tail, 4);
        let length = u64::from(u32_at(tail, 12));
        let encoded = match flags {
            PLAIN => false,
            LZMA => true,
            other => return Err(Error::Flags(path, other)),
        };
        if offset.checked_add(length).is_none_or(|end| end > size) {
            return Err(Error::PastEnd(path));
        }
        entries.push(Entry {
            path,
            offset,
            length,
            encoded,
        });
        at += record;
    }
    Ok(Table::Entries(entries))
}

/// The bytes of the LZMA entry `path` out of its `stored` bytes: the plain
/// length, the properties' length, the properties, then the coded stream
/// (`IrosArc.GetData`).
pub fn decode(path: &str, stored: &[u8]) -> Result<Vec<u8>, Error> {
    let refused = || Error::Undecodable(path.to_string());
    if stored.len() < 8 {
        return Err(refused());
    }
    let size = u32_at(stored, 0) as usize;
    let props = u32_at(stored, 4) as usize;
    let body = &stored[8..];
    if props > body.len() {
        return Err(refused());
    }
    let (props, data) = body.split_at(props);
    lzma::decompress(props, data, size).ok_or_else(refused)
}

/// The `length` bytes at `at`, when one chunk holds them all.
fn span<'c>(chunks: &[(u64, &'c [u8])], at: u64, length: u64) -> Option<&'c [u8]> {
    chunks.iter().find_map(|&(offset, bytes)| {
        let from = usize::try_from(at.checked_sub(offset)?).ok()?;
        bytes.get(from..from.checked_add(usize::try_from(length).ok()?)?)
    })
}

/// The little-endian `u16` at `at`; the caller has checked the length.
fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

/// The little-endian `u32` at `at`; the caller has checked the length.
fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// The little-endian `u64` at `at`; the caller has checked the length.
fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32_at(bytes, at)) | (u64::from(u32_at(bytes, at + 4)) << 32)
}

/// A UTF-16LE name as a path, `\` turned into `/`. Lossy: one bad unit in a
/// name should not lose the whole archive.
fn utf16(bytes: &[u8]) -> String {
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair));
    char::decode_utf16(units)
        .map(|c| match c {
            Ok('\\') => '/',
            Ok(c) => c,
            Err(_) => char::REPLACEMENT_CHARACTER,
        })
        .collect()
}

/// Builds archives for the tests and the fixture generator.
#[cfg(test)]
pub mod build {
    use super::{LZMA, MAGIC, PLAIN, VERSION};

    /// A made-up LZMA payload as 7th Heaven stores one: plain length 134,
    /// properties' length 5, the properties, the coded stream. Coded by
    /// Python's `lzma` module (`FORMAT_ALONE`, its header cut to the
    /// properties) from [`LZMA_TEXT`].
    pub const LZMA_STORED: [u8; 113] = [
        0x86, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x5d, 0x00, 0x00, 0x80, 0x00, 0x00, 0x26,
        0x98, 0x48, 0x86, 0x6c, 0xff, 0x45, 0x4a, 0x9f, 0x1f, 0x8f, 0xb2, 0xf8, 0xb2, 0x14, 0xf1,
        0xc3, 0xd7, 0x3c, 0xf3, 0x7b, 0xf9, 0xca, 0x8c, 0x9f, 0xb8, 0x56, 0xa9, 0x89, 0x12, 0xc2,
        0xd5, 0x1c, 0x2c, 0x05, 0x00, 0xc5, 0xbd, 0xb7, 0xc7, 0x7f, 0x70, 0x9b, 0xb8, 0xca, 0xaa,
        0xbf, 0x76, 0x9a, 0x1f, 0x55, 0x1f, 0x5c, 0xef, 0x03, 0x47, 0x76, 0x99, 0x26, 0x1e, 0x5c,
        0xa1, 0x71, 0xbb, 0x86, 0xe7, 0xb3, 0x77, 0xc0, 0x70, 0x2c, 0x9a, 0xc8, 0x20, 0x55, 0x69,
        0x6f, 0x3b, 0x6b, 0xb7, 0xe9, 0xbd, 0x0c, 0x13, 0x09, 0x09, 0x83, 0x43, 0xbe, 0x06, 0xcb,
        0x0d, 0x98, 0x07, 0xc1, 0xfb, 0xe4, 0xec, 0x80,
    ];

    /// What [`LZMA_STORED`] decodes to.
    pub const LZMA_TEXT: &[u8] = b"Made-up payload for the ff7 package's LZMA test.\n\
        Seventh Heaven packs this line twice. Seventh Heaven packs this line twice. The end.\n";

    /// An archive of `files`, each a path, whether its bytes are LZMA, and its
    /// stored bytes: the header, the table at 16 with `\` separators, then
    /// the stored bytes in table order.
    pub fn archive(files: &[(&str, bool, &[u8])]) -> Vec<u8> {
        let names: Vec<Vec<u8>> = files
            .iter()
            .map(|(path, _, _)| {
                path.encode_utf16()
                    .map(|unit| {
                        if unit == u16::from(b'/') {
                            u16::from(b'\\')
                        } else {
                            unit
                        }
                    })
                    .flat_map(u16::to_le_bytes)
                    .collect()
            })
            .collect();
        let table: usize = 4 + names.iter().map(|name| 4 + name.len() + 16).sum::<usize>();
        let mut out = Vec::from(*MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&(files.len() as u32).to_le_bytes());
        let mut at = (16 + table) as u64;
        for ((_, lzma, bytes), name) in files.iter().zip(&names) {
            out.extend_from_slice(&((4 + name.len() + 16) as u16).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(name);
            out.extend_from_slice(&(if *lzma { LZMA } else { PLAIN }).to_le_bytes());
            out.extend_from_slice(&at.to_le_bytes());
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            at += bytes.len() as u64;
        }
        for (_, _, bytes) in files {
            out.extend_from_slice(bytes);
        }
        out
    }

    /// Runs [`super::read_table`] over `archive` as umodm does: reads each
    /// range it asks for, until it returns the entries or fails. Also returns
    /// how many rounds it took.
    pub fn table(archive: &[u8]) -> (Result<Vec<super::Entry>, super::Error>, usize) {
        let mut read: Vec<(u64, Vec<u8>)> = Vec::new();
        for round in 1..=16 {
            let chunks: Vec<(u64, &[u8])> = read
                .iter()
                .map(|(offset, bytes)| (*offset, bytes.as_slice()))
                .collect();
            match super::read_table(archive.len() as u64, &chunks) {
                Ok(super::Table::Entries(entries)) => return (Ok(entries), round),
                Ok(super::Table::Need(spans)) => {
                    for (offset, length) in spans {
                        let (from, to) = (offset as usize, (offset + length) as usize);
                        read.push((offset, archive[from..to].to_vec()));
                    }
                }
                Err(error) => return (Err(error), round),
            }
        }
        panic!("read_table did not finish in 16 rounds");
    }
}

#[cfg(test)]
mod tests {
    use super::build::{LZMA_STORED, LZMA_TEXT, archive, table};
    use super::*;

    #[test]
    fn a_table_reads_back_paths_spans_and_encodings() {
        let bytes = archive(&[
            ("mod.xml", false, b"<ModInfo/>"),
            ("cbui/hand.png", false, &[1, 2, 3]),
            ("hext/a.txt", true, &LZMA_STORED),
        ]);
        let (entries, rounds) = table(&bytes);
        let entries = entries.expect("a table");
        assert_eq!(
            rounds, 4,
            "reads the header, the count, the records, then answers"
        );
        let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["mod.xml", "cbui/hand.png", "hext/a.txt"]);
        let read = |e: &Entry| &bytes[e.offset as usize..(e.offset + e.length) as usize];
        assert_eq!(read(&entries[0]), b"<ModInfo/>");
        assert_eq!(read(&entries[1]), [1, 2, 3]);
        assert!(!entries[0].encoded && entries[2].encoded);
        assert_eq!(
            decode(&entries[2].path, read(&entries[2])).unwrap(),
            LZMA_TEXT
        );
    }

    /// A table longer than the first estimate is asked for again from the
    /// record it stopped at.
    #[test]
    fn a_long_table_is_read_in_more_rounds() {
        let long = "x".repeat(600);
        let names: Vec<String> = (0..300).map(|i| format!("{long}/{i}")).collect();
        let files: Vec<(&str, bool, &[u8])> = names
            .iter()
            .map(|name| (name.as_str(), false, b"y".as_slice()))
            .collect();
        let (entries, rounds) = table(&archive(&files));
        assert_eq!(entries.expect("a table").len(), 300);
        assert!(rounds > 4, "{rounds} rounds");
    }

    #[test]
    fn what_is_not_an_iro_says_so() {
        let bytes = archive(&[("mod.xml", false, b"x")]);
        assert_eq!(table(b"not an iro at all").0, Err(Error::NotAnIro));
        let mut version = bytes.clone();
        version[4] = 9;
        assert_eq!(table(&version).0, Err(Error::Version(0x0001_0009)));
        assert_eq!(table(&bytes[..20]).0, Err(Error::Truncated("its table")));
        let mut count = bytes.clone();
        count[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(table(&count).0, Err(Error::Truncated("its table")));
    }

    #[test]
    fn a_flag_other_than_plain_or_lzma_is_refused_by_name() {
        let mut bytes = archive(&[("a/b.txt", false, b"x")]);
        // The record's flags follow its lengths and its name.
        let flags = 20 + 4 + 2 * "a/b.txt".len();
        bytes[flags] = 1;
        let error = table(&bytes).0.unwrap_err();
        assert_eq!(error, Error::Flags("a/b.txt".into(), 1));
        assert!(error.to_string().contains("a/b.txt"), "{error}");
    }

    #[test]
    fn an_entry_past_the_end_is_refused() {
        let bytes = archive(&[("a", false, b"xyz")]);
        assert_eq!(
            table(&bytes[..bytes.len() - 1]).0,
            Err(Error::PastEnd("a".into()))
        );
    }

    #[test]
    fn a_damaged_lzma_payload_is_refused() {
        assert_eq!(
            decode("a", &LZMA_STORED[..60]),
            Err(Error::Undecodable("a".into()))
        );
        assert_eq!(decode("a", &[1, 2]), Err(Error::Undecodable("a".into())));
        let mut props = LZMA_STORED;
        props[4] = 0xff;
        assert_eq!(decode("a", &props), Err(Error::Undecodable("a".into())));
    }
}
