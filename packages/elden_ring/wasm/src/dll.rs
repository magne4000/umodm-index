//! Which DLLs are made for Mod Engine 2: those that export
//! `modengine_ext_init`, which it calls once it loaded them
//! (https://github.com/soulsmods/ModEngine2/blob/main/src/modengine/extension_set.cpp).
//!
//! Mod Engine 2 loads every DLL before the game's own code runs. Mod Engine 3
//! does so only with `load_early`, and calls that function too
//! (https://github.com/garyttierney/me3/blob/v0.14.0/crates/mod-host/src/host.rs).
//! Seamless Co-op is such a DLL, and stops the game when it loads later:
//! "please make sure seamless co-op is loaded early"
//! (https://github.com/garyttierney/me3/issues/688).
//!
//! The names a DLL exports are read a few bytes at a time: a DLL may be large,
//! and only its export table says them.
//! https://learn.microsoft.com/en-us/windows/win32/debug/pe-format

/// What Mod Engine 2 calls in a DLL made for it.
const ENTRY: &[u8] = b"modengine_ext_init";

/// The bytes of a DLL's start that hold its headers.
const HEADERS: u64 = 4096;

/// How many names one made for Mod Engine 2 exports at most, and the bytes they
/// take: a DLL with more is a library of something else.
const NAMES: u32 = 1 << 14;
const TEXT: u64 = 1 << 20;

/// A range of a file: its offset and its length.
pub type Range = (u64, u64);

/// Whether the DLL of `size` bytes is made for Mod Engine 2. `read` gives the
/// bytes of a range asked for before; `Err` is the range to ask for next. A file
/// that is no DLL of 64 bits is not.
pub fn is_extension<'b>(
    size: u64,
    read: impl Fn(Range) -> Option<&'b [u8]>,
) -> Result<bool, Range> {
    // A range past the file's end holds nothing.
    let get = |offset: u64, length: u64| -> Result<&'b [u8], Range> {
        let length = length.min(size.saturating_sub(offset));
        if length == 0 {
            return Ok(&[]);
        }
        read((offset, length)).ok_or((offset, length))
    };
    let start = get(0, HEADERS)?;
    let Some(table) = headers(start) else {
        return Ok(false);
    };
    let Some(directory) = table.offset(table.exports) else {
        return Ok(false);
    };
    let directory = get(directory, 40)?;
    let (Some(count), Some(names)) = (u32_at(directory, 24), u32_at(directory, 32)) else {
        return Ok(false);
    };
    let Some(names) = table.offset(names).filter(|_| count <= NAMES) else {
        return Ok(false);
    };
    // Where each name is, then all the names at once: they lie together.
    let places = get(names, 4 * u64::from(count))?;
    let places: Vec<u64> = (0..places.len() / 4)
        .filter_map(|index| table.offset(u32_at(places, 4 * index)?))
        .collect();
    let (Some(&first), Some(&last)) = (places.iter().min(), places.iter().max()) else {
        return Ok(false);
    };
    let length = last - first + ENTRY.len() as u64 + 1;
    if length > TEXT {
        return Ok(false);
    }
    let text = get(first, length)?;
    Ok(places.iter().any(|place| {
        let from = usize::try_from(place - first).unwrap_or(usize::MAX);
        let name = text.get(from..).and_then(|text| text.strip_prefix(ENTRY));
        name.is_some_and(|rest| rest.first().is_none_or(|&byte| byte == 0))
    }))
}

/// What the headers of a DLL say of where things lie in it.
struct Headers {
    /// The address of its export table.
    exports: u32,
    /// Each section's address and length in memory, and its offset in the file.
    sections: Vec<(u32, u32, u32)>,
}

impl Headers {
    /// Where the address `address` lies in the file.
    fn offset(&self, address: u32) -> Option<u64> {
        let (start, _, at) = self
            .sections
            .iter()
            .find(|(start, length, _)| address >= *start && address - start < *length)?;
        Some(u64::from(address - start) + u64::from(*at))
    }
}

/// Reads the headers in `start`, a DLL's first bytes; none for another file, or
/// a DLL that exports nothing.
fn headers(start: &[u8]) -> Option<Headers> {
    if !start.starts_with(b"MZ") {
        return None;
    }
    let pe = usize::try_from(u32_at(start, 0x3c)?).ok()?;
    if start.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let count = usize::from(u16_at(start, pe + 6)?);
    let optional = usize::from(u16_at(start, pe + 20)?);
    // The magic number of a program of 64 bits, the only ones the game loads.
    if u16_at(start, pe + 24)? != 0x20b {
        return None;
    }
    let exports = u32_at(start, pe + 24 + 112).filter(|&address| address != 0)?;
    let sections = (0..count)
        .map(|index| {
            let at = pe + 24 + optional + 40 * index;
            let length = u32_at(start, at + 8)?.max(u32_at(start, at + 16)?);
            Some((u32_at(start, at + 12)?, length, u32_at(start, at + 20)?))
        })
        .collect::<Option<_>>()?;
    Some(Headers { exports, sections })
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let own = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(own.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let own = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(own.try_into().ok()?))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A DLL that exports `names`, sorted, and nothing else.
    pub(crate) fn dll(names: &[&str]) -> Vec<u8> {
        const SECTION: usize = 0x400;
        const ADDRESS: u32 = 0x1000;
        let mut bytes = vec![0; SECTION];
        let put = |bytes: &mut Vec<u8>, at: usize, value: &[u8]| {
            bytes[at..at + value.len()].copy_from_slice(value);
        };
        put(&mut bytes, 0, b"MZ");
        put(&mut bytes, 0x3c, &0x80u32.to_le_bytes());
        put(&mut bytes, 0x80, b"PE\0\0");
        put(&mut bytes, 0x86, &1u16.to_le_bytes());
        put(&mut bytes, 0x94, &240u16.to_le_bytes());
        put(&mut bytes, 0x98, &0x20bu16.to_le_bytes());
        put(&mut bytes, 0x98 + 112, &ADDRESS.to_le_bytes());
        let header = 0x98 + 240;
        put(&mut bytes, header + 8, &0x1000u32.to_le_bytes());
        put(&mut bytes, header + 12, &ADDRESS.to_le_bytes());
        put(&mut bytes, header + 16, &0x200u32.to_le_bytes());
        put(&mut bytes, header + 20, &0x400u32.to_le_bytes());
        let mut table = vec![0u8; 40];
        put(&mut table, 24, &(names.len() as u32).to_le_bytes());
        put(&mut table, 32, &(ADDRESS + 40).to_le_bytes());
        let mut text = Vec::new();
        for name in names {
            let at = ADDRESS + 40 + 4 * names.len() as u32 + text.len() as u32;
            table.extend(at.to_le_bytes());
            text.extend(name.bytes().chain([0]));
        }
        table.extend(text);
        bytes.extend(table);
        bytes
    }

    /// Asks for each range as umodm gives them; returns the answer and how many
    /// were asked for.
    fn asked(bytes: &[u8]) -> (bool, usize) {
        let mut ranges: Vec<Range> = Vec::new();
        loop {
            let read = |range: Range| {
                let known = ranges.contains(&range);
                known.then(|| &bytes[range.0 as usize..(range.0 + range.1) as usize])
            };
            match is_extension(bytes.len() as u64, read) {
                Ok(is) => return (is, ranges.len()),
                Err(range) => ranges.push(range),
            }
        }
    }

    #[test]
    fn a_dll_made_for_mod_engine_2_exports_its_entry() {
        assert_eq!(asked(&dll(&["modengine_ext_init"])), (true, 4));
        let many = ["a", "b", "modengine_ext_init", "z1", "z2", "z3"];
        assert!(asked(&dll(&many)).0);
        assert!(!asked(&dll(&["DllMain", "modengine_ext_initial"])).0);
        assert!(!asked(&dll(&[])).0);
    }

    #[test]
    fn another_file_is_no_such_dll() {
        for bytes in [
            &b"made up"[..],
            b"",
            b"MZ",
            &dll(&["modengine_ext_init"])[..0x100],
        ] {
            assert!(!asked(bytes).0);
        }
    }
}
