//! The Witcher 3's `.bundle` archives, and the `metadata.store` the game finds
//! their files with.
//!
//! A bundle is a header of 32 bytes, a table with a row for each file, then the
//! files, each packed on its own. It is read by range: [`header`], [`table`],
//! then [`unpack()`] for each file wanted, so nobody holds a whole one. [`write()`]
//! makes a bundle, and [`store()`] the `metadata.store` that goes with it.
//!
//! The game up to 4.04 has version 3 and the Remastered version 5. Every number
//! is little-endian. The format facts come from 1vanK's Witcher-3-BUNDLE-Extract
//! (public domain) and Witcher3FontTool (MIT) for version 3, and from W3Bundle
//! and W3ModWorkbench (MIT) for version 5.

mod doboz;
mod store;
#[cfg(test)]
mod tests;
mod unpack;
mod write;

pub use store::store;
pub use unpack::unpack;
pub use write::write;

const MAGIC: &[u8] = b"POTATO70";

/// How long the header is; the table starts there.
pub const HEADER: u64 = 0x20;

/// How long the path in a row is, its end filled with zeros.
const PATH: usize = 0x100;

/// What the files' places are multiples of.
const ALIGNMENT: usize = 16;

const DAMAGED: &str = "the bundle is damaged: its list of files cannot be read";

/// A bundle's version, and with it that of its `metadata.store`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    /// The game up to 4.04, whose `metadata.store` is version 6.
    V3,
    /// The Remastered, whose `metadata.store` is version 7.
    V5,
}

impl Version {
    /// How long a row of the table is.
    fn row(self) -> usize {
        match self {
            Version::V3 => 0x140,
            Version::V5 => 0x130,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub version: Version,
    /// How long the table is, in bytes.
    pub table: u32,
}

/// A file of a bundle, as its row in the table says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Where the game has it, with `\` between folders.
    pub path: String,
    /// Where its bytes start in the bundle.
    pub offset: u64,
    /// How long it is once unpacked.
    pub size: u32,
    /// How long it is in the bundle.
    pub packed: u32,
    /// The CRC-32 of its bytes once unpacked. Some mods have a wrong one: see
    /// [`unpack()`].
    pub crc: u32,
    /// How it is packed: 0 not at all, 1 zlib, 2 Snappy, 3 Doboz, 4 LZ4, 5 LZ4 HC.
    pub compression: u32,
}

/// Reads the header, the first [`HEADER`] bytes of a bundle. The bundle's size
/// in it is not read: the modkit writes another one than the file's.
pub fn header(bytes: &[u8]) -> Result<Header, String> {
    if !bytes.starts_with(MAGIC) {
        return Err("it is not a bundle of The Witcher 3".into());
    }
    if bytes.len() < HEADER as usize {
        return Err("the bundle is damaged: unexpected end of file".into());
    }
    let version = match u16::from_le_bytes([bytes[0x14], bytes[0x15]]) {
        3 => Version::V3,
        5 => Version::V5,
        other => return Err(format!("a bundle of version {other} is not supported")),
    };
    let table = u32_at(bytes, 0x10);
    if !(table as usize).is_multiple_of(version.row()) {
        return Err(DAMAGED.into());
    }
    Ok(Header { version, table })
}

/// Reads the files' rows from the bytes right after the header, `header.table`
/// of them. A path that would leave the game's folder refuses the bundle. The
/// caller checks each offset against the bundle's length.
pub fn table(header: &Header, bytes: &[u8]) -> Result<Vec<Entry>, String> {
    let entry = |row: Row<'_>| {
        let path = text(row.path);
        check(&path)?;
        Ok(Entry {
            path,
            offset: row.offset,
            size: row.size,
            packed: row.packed,
            crc: row.crc,
            compression: row.compression,
        })
    };
    rows(header, bytes)?.map(entry).collect()
}

/// The files of a bundle in memory, each of which lies inside it.
pub fn entries_of(whole: &[u8]) -> Result<Vec<Entry>, String> {
    let header = header(whole)?;
    let entries = table(&header, &whole[HEADER as usize..])?;
    let length = whole.len() as u64;
    let cut = |entry: &&Entry| {
        let end = entry.offset.checked_add(u64::from(entry.packed));
        end.is_none_or(|end| end > length)
    };
    match entries.iter().find(cut) {
        Some(Entry { path, .. }) => Err(format!("the bundle is damaged: {path} is incomplete")),
        None => Ok(entries),
    }
}

/// The CRC-32 of zip and zlib, which a bundle has of each file unpacked.
pub fn crc32(bytes: &[u8]) -> u32 {
    static TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut at = 0;
        while at < table.len() {
            let mut crc = at as u32;
            let mut bit = 0;
            while bit < 8 {
                crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
                bit += 1;
            }
            table[at] = crc;
            at += 1;
        }
        table
    };
    !bytes.iter().fold(!0, |crc, byte| {
        TABLE[usize::from(crc as u8 ^ byte)] ^ (crc >> 8)
    })
}

/// A row of the table, its path in the bytes the bundle has.
struct Row<'a> {
    path: &'a [u8],
    offset: u64,
    size: u32,
    packed: u32,
    crc: u32,
    compression: u32,
}

fn rows<'a>(
    header: &Header,
    bytes: &'a [u8],
) -> Result<impl Iterator<Item = Row<'a>> + use<'a>, String> {
    let version = header.version;
    let table = bytes.get(..header.table as usize).ok_or(DAMAGED)?;
    Ok(table.chunks_exact(version.row()).map(move |row| {
        let path = &row[..PATH];
        let end = path.iter().position(|byte| *byte == 0).unwrap_or(PATH);
        let path = &path[..end];
        match version {
            Version::V3 => Row {
                path,
                offset: u32_at(row, 0x11C).into(),
                size: u32_at(row, 0x114),
                packed: u32_at(row, 0x118),
                crc: u32_at(row, 0x138),
                compression: u32_at(row, 0x13C),
            },
            Version::V5 => Row {
                path,
                offset: u64_at(row, 0x110),
                size: u32_at(row, 0x118),
                packed: u32_at(row, 0x11C),
                crc: u32_at(row, 0x120),
                compression: u32_at(row, 0x124),
            },
        }
    }))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    let mut number = [0; 4];
    number.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(number)
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32_at(bytes, at)) | u64::from(u32_at(bytes, at + 4)) << 32
}

/// A path as text: UTF-8, else Latin-1, which older tools write.
fn text(path: &[u8]) -> String {
    match str::from_utf8(path) {
        Ok(path) => path.to_owned(),
        Err(_) => path.iter().copied().map(char::from).collect(),
    }
}

/// Refuses a path that is not a file's inside the game's folder.
fn check(path: &str) -> Result<(), String> {
    let mut parts = path.split(['\\', '/']);
    if path.contains([':', '\0']) || parts.any(|part| matches!(part, "" | "." | "..")) {
        return Err(format!("the bundle has a file with a bad path: '{path}'"));
    }
    Ok(())
}

/// A byte of a path as the game compares it: a small letter, and `\` between
/// folders.
fn fold(byte: u8) -> u8 {
    match byte {
        b'/' => b'\\',
        _ => byte.to_ascii_lowercase(),
    }
}
