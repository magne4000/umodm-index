//! Writes a bundle.

use super::{ALIGNMENT, HEADER, MAGIC, PATH, Version, check, crc32, fold};

/// Makes a bundle of `files`, each a path in the game and its bytes. They are kept
/// as they are and sorted by path, so the same files give the same bundle in any
/// order. Either separator is taken, and `\` written.
///
/// An empty file is left out, as the game's own packer does. A path the game
/// cannot have, or the same path twice, is an error.
pub fn write(version: Version, files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut files: Vec<&(String, Vec<u8>)> =
        files.iter().filter(|(_, it)| !it.is_empty()).collect();
    for (path, _) in &files {
        check(path)?;
        // A zero ends it.
        if path.len() >= PATH {
            return Err(format!("the game cannot have a path this long: {path}"));
        }
    }
    files.sort_by(|(a, _), (b, _)| a.bytes().map(fold).cmp(b.bytes().map(fold)));
    for pair in files.windows(2) {
        let [a, b] = [&pair[0].0, &pair[1].0];
        if a.bytes().map(fold).eq(b.bytes().map(fold)) {
            return Err(format!("the bundle would have {b} twice"));
        }
    }

    let table = files.len() * version.row();
    let start = HEADER as usize + table;
    let first = match version {
        // Where the game's own bundles and the modkit's have it.
        Version::V3 => start.next_multiple_of(0x1000),
        Version::V5 => start,
    };
    let aligned = |bytes: &Vec<u8>| bytes.len().next_multiple_of(ALIGNMENT);
    let data: usize = files.iter().map(|(_, bytes)| aligned(bytes)).sum();
    // Every number below is at most this one.
    let size = u32::try_from(first + data)
        .map_err(|_| "the files are too big for one bundle".to_owned())?;

    let mut out = Vec::with_capacity(size as usize);
    out.extend(MAGIC);
    out.extend(size.to_le_bytes());
    match version {
        Version::V3 => {
            out.extend((data as u32).to_le_bytes());
            out.extend((table as u32).to_le_bytes());
            out.extend([3, 0, 1, 0]);
            // What the game's own have here.
            out.extend([0, 0x13, 0x13, 0x13, 0x13, 0x13, 0x13, 0x13]);
        }
        Version::V5 => {
            // The size has 8 bytes.
            out.extend([0; 4]);
            out.extend((table as u32).to_le_bytes());
            out.extend([5, 0]);
            out.extend((start as u32).to_le_bytes());
        }
    }
    out.resize(HEADER as usize, 0);

    let mut offset = first as u32;
    for (path, bytes) in &files {
        let row = out.len();
        out.extend(
            path.bytes()
                .map(|byte| if byte == b'/' { b'\\' } else { byte }),
        );
        // The path's end, and a hash of 16 bytes the modkit leaves empty too.
        out.resize(row + PATH + 16, 0);
        let length = (bytes.len() as u32).to_le_bytes();
        match version {
            Version::V3 => {
                out.extend([0; 4]);
                out.extend(length);
                out.extend(length);
                out.extend(offset.to_le_bytes());
                // The date, the time and 16 bytes that are always zeros.
                out.extend([0; 24]);
            }
            Version::V5 => {
                out.extend(u64::from(offset).to_le_bytes());
                out.extend(length);
                out.extend(length);
            }
        }
        out.extend(crc32(bytes).to_le_bytes());
        // Not packed: 0. Version 5 has 8 more bytes of zeros.
        out.resize(row + version.row(), 0);
        offset += aligned(bytes) as u32;
    }

    out.resize(first, 0);
    for (_, bytes) in &files {
        out.resize(out.len().next_multiple_of(ALIGNMENT), 0);
        out.extend(bytes);
    }
    if version == Version::V3 {
        // Version 3 is as long as its header says; the packer of version 5 only
        // rounds the number.
        out.resize(size as usize, 0);
    }
    Ok(out)
}
