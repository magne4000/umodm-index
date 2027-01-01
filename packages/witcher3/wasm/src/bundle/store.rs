//! Writes the `metadata.store` of a bundle: the list the game finds a file with.
//!
//! After a header come the strings, then tables, each with its count before it:
//! the files, where each one is, the bundles, the buffers, the folders, each
//! file's folder and name, and the hash of each path. The first three start with
//! an empty row, so the first file is number 1.

use std::collections::BTreeMap;

use super::{ALIGNMENT, DAMAGED, HEADER, Row, Version, fold, header, rows, text, u32_at, u64_at};

const MAGIC: &[u8] = b"\x03VTM";

/// A folder the files are in; the first one is the root.
#[derive(Default)]
struct Folder<'a> {
    name: &'a [u8],
    parent: usize,
    children: Vec<usize>,
}

/// Makes the `metadata.store` for the bundle `bundle`, alone in its folder under
/// the name `bundle_name`. For version 5 it is what the game's own tool writes, to
/// the byte, and for version 3 what the modkit wrote for a mod of one file. Files
/// named `…_censored` are listed too, which the tool leaves out.
///
/// `version` is the game's: another one in the bundle is an error. So is a
/// `.buffer`, a part of another file that goes in a bundle of its own.
pub fn store(version: Version, bundle_name: &str, bundle: &[u8]) -> Result<Vec<u8>, String> {
    let header = header(bundle)?;
    if header.version != version {
        return Err(format!(
            "{bundle_name} is for another edition of The Witcher 3"
        ));
    }
    let mut files: Vec<Row<'_>> = rows(&header, &bundle[HEADER as usize..])?.collect();
    let part = |file: &&Row<'_>| {
        let end = file.path.last_chunk::<7>();
        end.is_some_and(|end| end.eq_ignore_ascii_case(b".buffer"))
    };
    if let Some(file) = files.iter().find(part) {
        let path = text(file.path);
        return Err(format!(
            "{path} is a part of another file: umodm cannot list it"
        ));
    }
    files.sort_by_key(|file| file.offset);

    // The data goes up to the size the header says, which may be past the file's end.
    let said = match version {
        Version::V3 => u32_at(bundle, 0x08).into(),
        Version::V5 => u64_at(bundle, 0x08),
    };
    let end = said.max(bundle.len() as u64);
    let end = end.checked_next_multiple_of(ALIGNMENT as u64);
    let end = end.filter(|end| version == Version::V5 || u32::try_from(*end).is_ok());
    let start = header.table.checked_add(HEADER as u32).ok_or(DAMAGED)?;
    let data = end.ok_or(DAMAGED)? - u64::from(start);

    // Folders in the order the files first name them, then numbered with each
    // one's own right after it.
    let mut folders = vec![Folder::default()];
    let mut known = BTreeMap::new();
    let mut homes = Vec::with_capacity(files.len());
    for file in &files {
        let mut parts = file.path.split(|byte| matches!(byte, b'\\' | b'/'));
        let name = parts.next_back().unwrap_or_default();
        let home = parts.fold(0, |parent, name| {
            *known.entry((parent, name)).or_insert_with(|| {
                let new = folders.len();
                folders[parent].children.push(new);
                folders.push(Folder {
                    name,
                    parent,
                    children: Vec::new(),
                });
                new
            })
        });
        homes.push((home, name));
    }
    let mut numbers = vec![0; folders.len()];
    let mut order = Vec::with_capacity(folders.len());
    let mut next = vec![0];
    while let Some(folder) = next.pop() {
        numbers[folder] = order.len() as u32;
        order.push(folder);
        next.extend(folders[folder].children.iter().rev());
    }

    let mut strings = Vec::new();
    let mut string = |text: &[u8]| {
        let at = strings.len() as u32;
        strings.extend(text);
        strings.push(0);
        at
    };
    string(b"");
    let bundle_name = string(bundle_name.as_bytes());
    let paths: Vec<u32> = files.iter().map(|file| string(file.path)).collect();
    let folder_names: Vec<u32> = order.iter().map(|at| string(folders[*at].name)).collect();
    let names: Vec<u32> = match version {
        Version::V3 => homes.iter().map(|(_, name)| string(name)).collect(),
        // The end of the path is the name.
        Version::V5 => (files.iter().zip(&paths).zip(&homes))
            .map(|((file, path), (_, name))| path + (file.path.len() - name.len()) as u32)
            .collect(),
    };
    // Every place in the strings is under this one.
    u32::try_from(strings.len()).map_err(|_| DAMAGED)?;

    let largest = |of: fn(&Row<'_>) -> u32| files.iter().map(of).max().unwrap_or(0);
    let mut out = Out(MAGIC.to_vec());
    out.numbers(&[match version {
        Version::V3 => 6,
        Version::V5 => 7,
    }]);
    out.numbers(&[largest(|file| file.packed), largest(|file| file.size)]);
    out.count(strings.len());
    out.0.extend(strings);

    let numbered = || (1..).zip(&files);
    out.count(files.len() + 1);
    out.numbers(&[0; 8]);
    for ((number, file), path) in numbered().zip(&paths) {
        let Row {
            packed,
            size,
            compression,
            ..
        } = *file;
        // The two zeros are the file's buffers: which is the first, and how many.
        out.numbers(&match version {
            Version::V3 => [*path, 0, packed, size, number, compression, 0, 0],
            Version::V5 => [*path, 0, packed, size, number, 0, 0, compression],
        });
    }

    out.count(files.len() + 1);
    match version {
        Version::V3 => {
            out.numbers(&[0; 5]);
            for (number, file) in numbered() {
                out.numbers(&[number, 1, file.offset as u32, file.packed, 0]);
            }
        }
        Version::V5 => {
            out.numbers(&[0; 6]);
            for (number, file) in numbered() {
                let [low, high] = halves(file.offset);
                out.numbers(&[low, high, file.packed, 0, number, 1]);
            }
        }
    }

    out.count(2);
    out.numbers(&[0; 6]);
    let [low, high] = halves(data);
    let count = files.len() as u32;
    out.numbers(&match version {
        Version::V3 => [bundle_name, 1, count, low, start, 0],
        Version::V5 => [low, high, start, bundle_name, 1, count],
    });

    // The buffers.
    out.count(0);

    out.count(order.len());
    for (folder, name) in order.iter().zip(&folder_names) {
        out.numbers(&[*name, numbers[folders[*folder].parent]]);
    }

    out.count(files.len());
    for ((number, (home, _)), name) in (1..).zip(&homes).zip(&names) {
        out.numbers(&[number, numbers[*home], *name]);
    }

    let mut hashes: Vec<(u64, u32)> = numbered()
        .map(|(number, file)| (hash(file.path), number))
        .collect();
    hashes.sort_unstable();
    out.count(hashes.len());
    for (hash, number) in hashes {
        let [low, high] = halves(hash);
        // Version 6 has the number in 8 bytes. Version 7 has 4 the game does not
        // read, and these are what its tool leaves there.
        let rest = match version {
            Version::V5 if number != 1 => u32::MAX,
            _ => 0,
        };
        out.numbers(&[low, high, number, rest]);
    }
    Ok(out.0)
}

/// What the game looks a path up by: FNV-1a of 64 bits, without the case.
fn hash(path: &[u8]) -> u64 {
    path.iter().fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
        (hash ^ u64::from(fold(*byte))).wrapping_mul(0x100_0000_01B3)
    })
}

/// A number of 8 bytes as two of 4, the low one first.
fn halves(number: u64) -> [u32; 2] {
    [number as u32, (number >> 32) as u32]
}

struct Out(Vec<u8>);

impl Out {
    fn numbers(&mut self, numbers: &[u32]) {
        self.0
            .extend(numbers.iter().flat_map(|it| it.to_le_bytes()));
    }

    /// A count: 6 bits in the first byte and 7 in each after, the lowest first.
    /// 0x40 in the first and 0x80 in the others say another follows. None is 0x80.
    fn count(&mut self, count: usize) {
        if count == 0 {
            self.0.push(0x80);
            return;
        }
        let mut rest = count >> 6;
        self.0
            .push((count & 0x3F) as u8 | if rest > 0 { 0x40 } else { 0 });
        while rest > 0 {
            let byte = (rest & 0x7F) as u8;
            rest >>= 7;
            self.0.push(byte | if rest > 0 { 0x80 } else { 0 });
        }
    }
}
