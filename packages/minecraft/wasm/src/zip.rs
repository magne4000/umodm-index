//! A jar's table and entries, read by range
//! (<https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT>). A range
//! not read yet is `Pending`: the caller asks for it and starts again.

use miniz_oxide::inflate::decompress_to_vec_with_limit;

/// The most an entry this package reads may weigh once inflated: a jar
/// inside a jar is the largest.
const LARGEST: usize = 128 << 20;

/// The end record's length, and the longest comment after it.
const END: u64 = 22;
const COMMENT: u64 = 0xFFFF;

/// An entry's local header, without its name and extra field.
const LOCAL: u64 = 30;

/// More than an entry's own extra field takes, which the table does not say.
const EXTRA: u64 = 1024;

/// Why something was not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    /// A range was asked for.
    Pending,
    /// The jar is not one this reads.
    Bad(&'static str),
}

/// A file read by range.
pub struct Ranges<'r> {
    pub size: u64,
    /// The bytes from an offset, for a length; none asks for them.
    pub read: &'r dyn Fn(u64, u64) -> Option<Vec<u8>>,
}

impl Ranges<'_> {
    fn get(&self, offset: u64, length: u64) -> Result<Vec<u8>, Unread> {
        (self.read)(offset, length).ok_or(Unread::Pending)
    }
}

/// One entry of the table.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    method: u16,
    packed: u64,
    offset: u64,
}

impl Entry {
    /// Its length in the zip.
    pub fn packed(&self) -> u64 {
        self.packed
    }
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The entries of the zip in `file`.
pub fn entries(file: &Ranges<'_>) -> Result<Vec<Entry>, Unread> {
    const CUT: Unread = Unread::Bad("unexpected end of file");
    let tail_at = file.size.saturating_sub(END + COMMENT);
    let tail = file.get(tail_at, file.size - tail_at)?;
    let end = (0..=tail.len().saturating_sub(END as usize))
        .rev()
        .find(|&at| tail[at..].starts_with(b"PK\x05\x06"))
        .ok_or(Unread::Bad("it is not a zip archive"))?;
    let count = u16_at(&tail, end + 10).ok_or(CUT)?;
    let size = u32_at(&tail, end + 12).ok_or(CUT)?;
    let offset = u32_at(&tail, end + 16).ok_or(CUT)?;
    if count == u16::MAX || size == u32::MAX || offset == u32::MAX {
        return Err(Unread::Bad("zip64 archives are not supported"));
    }
    let table = file.get(u64::from(offset), u64::from(size))?;
    let mut entries = Vec::with_capacity(usize::from(count));
    let mut at = 0;
    for _ in 0..count {
        if !table
            .get(at..)
            .is_some_and(|rest| rest.starts_with(b"PK\x01\x02"))
        {
            return Err(CUT);
        }
        let length = |field| u16_at(&table, at + field).map(usize::from).ok_or(CUT);
        let (name, extra, comment) = (length(28)?, length(30)?, length(32)?);
        let bytes = table.get(at + 46..at + 46 + name).ok_or(CUT)?;
        entries.push(Entry {
            name: String::from_utf8_lossy(bytes).into_owned(),
            method: u16_at(&table, at + 10).ok_or(CUT)?,
            packed: u32_at(&table, at + 20).ok_or(CUT)?.into(),
            offset: u32_at(&table, at + 42).ok_or(CUT)?.into(),
        });
        at += 46 + name + extra + comment;
    }
    Ok(entries)
}

/// The bytes of `entry` of `file`.
pub fn bytes(file: &Ranges<'_>, entry: &Entry) -> Result<Vec<u8>, Unread> {
    const CUT: Unread = Unread::Bad("unexpected end of file");
    let about = LOCAL + entry.name.len() as u64 + EXTRA + entry.packed;
    let local = file.get(entry.offset, about)?;
    if !local.starts_with(b"PK\x03\x04") {
        return Err(Unread::Bad("the archive is damaged"));
    }
    let length = |field| u16_at(&local, field).map(usize::from).ok_or(CUT);
    let start = LOCAL as usize + length(26)? + length(28)?;
    let packed = usize::try_from(entry.packed).map_err(|_| CUT)?;
    let packed = local.get(start..start + packed).ok_or(CUT)?;
    match entry.method {
        0 => Ok(packed.to_vec()),
        8 => decompress_to_vec_with_limit(packed, LARGEST)
            .map_err(|_| Unread::Bad("a file in it cannot be decompressed")),
        _ => Err(Unread::Bad(
            "the compression of a file in it is not supported",
        )),
    }
}

/// The zip held whole in `bytes`.
pub fn whole<T>(bytes: &[u8], with: impl FnOnce(&Ranges<'_>) -> T) -> T {
    let read = |offset: u64, length: u64| {
        let start = usize::try_from(offset).ok()?.min(bytes.len());
        let end = start
            .saturating_add(usize::try_from(length).ok()?)
            .min(bytes.len());
        Some(bytes[start..end].to_vec())
    };
    with(&Ranges {
        size: bytes.len() as u64,
        read: &read,
    })
}

/// A zip of `files`, deflated, for the tests.
#[cfg(test)]
pub fn write(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut table = Vec::new();
    for (name, bytes) in files {
        let packed = miniz_oxide::deflate::compress_to_vec(bytes, 6);
        let offset = out.len() as u32;
        // Version, flags, method; time, date; the sum, which nothing reads.
        let common = |out: &mut Vec<u8>| {
            out.extend([20, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend((packed.len() as u32).to_le_bytes());
            out.extend((bytes.len() as u32).to_le_bytes());
            out.extend((name.len() as u16).to_le_bytes());
        };
        out.extend(b"PK\x03\x04");
        common(&mut out);
        // An extra field the table does not have.
        out.extend(4u16.to_le_bytes());
        out.extend(name.as_bytes());
        out.extend([0xFE, 0xCA, 0, 0]);
        out.extend(&packed);
        table.extend(b"PK\x01\x02\x14\x00");
        common(&mut table);
        table.extend([0; 12]);
        table.extend(offset.to_le_bytes());
        table.extend(name.as_bytes());
    }
    let at = out.len() as u32;
    out.extend(&table);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((table.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}
