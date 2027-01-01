//! Doboz, which files of the classic game are packed with.
//!
//! A decoder of our own, written after the format in Attila T. Áfra's Doboz
//! (<https://github.com/nemequ/doboz>, zlib licence); it is not his software.
//!
//! First comes a byte of attributes: the format's version, 0, in bits 0 to 2,
//! how many bytes each size has less one in bits 3 to 5, and in bit 7 whether
//! the data is kept as it is. Then the size unpacked and the size packed, header
//! included, then the data. A word of 32 bits says what the next 31 items are,
//! the lowest bit first: 0 for a byte as it is, 1 for a match, a copy of bytes
//! already unpacked. Its top bit is set, so the word is 1 once all are read.
//! Four spare bytes end the data, so a match can always be read as a word.

/// The shortest match.
const SHORTEST: usize = 3;

/// Unpacks `packed` into `out`, whose length must be the size unpacked. Returns
/// that size, or nothing for damaged data.
pub fn decompress(packed: &[u8], out: &mut [u8]) -> Option<usize> {
    let size = out.len();
    let (&attributes, rest) = packed.split_first()?;
    let width = usize::from(attributes >> 3 & 7) + 1;
    if attributes & 7 != 0 || !width.is_power_of_two() {
        return None;
    }
    let (unpacked, rest) = rest.split_at_checked(width)?;
    let (whole, _) = rest.split_at_checked(width)?;
    if number(unpacked) != size as u64 {
        return None;
    }
    let whole = packed.get(..usize::try_from(number(whole)).ok()?)?;
    let mut data = whole.get(1 + 2 * width..)?;
    if attributes & 0x80 != 0 {
        out.copy_from_slice(data.get(..size)?);
        return Some(size);
    }
    let mut items = 1;
    let mut at = 0;
    while at < size {
        if items == 1 {
            items = u32::from_le_bytes(*data.first_chunk()?);
            data = &data[4..];
        }
        if items & 1 == 0 {
            let (byte, rest) = data.split_first()?;
            out[at] = *byte;
            data = rest;
            at += 1;
        } else {
            let (distance, length, taken) = found(u32::from_le_bytes(*data.first_chunk()?));
            data = &data[taken..];
            let from = at.checked_sub(distance).filter(|from| *from < at)?;
            let end = at + length;
            if end > size {
                return None;
            }
            if distance >= length {
                out.copy_within(from..from + length, at);
            } else {
                // The copy goes over its own bytes.
                for at in at..end {
                    out[at] = out[at - distance];
                }
            }
            at = end;
        }
        items >>= 1;
    }
    Some(size)
}

/// How far back a match starts, how long it is, and in how many bytes it says so.
/// The lowest bits tell its form.
fn found(word: u32) -> (usize, usize, usize) {
    let (distance, length, taken) = match word & 7 {
        0 | 4 => ((word & 0xFF) >> 2, 0, 1),
        1 | 5 => ((word & 0xFFFF) >> 2, 0, 2),
        2 | 6 => ((word & 0xFFFF) >> 6, word >> 2 & 0xF, 2),
        3 => ((word & 0xFF_FFFF) >> 8, word >> 3 & 0x1F, 3),
        _ => (word >> 11, word >> 3 & 0xFF, 4),
    };
    (distance as usize, length as usize + SHORTEST, taken)
}

/// A little-endian number of up to 8 bytes.
fn number(bytes: &[u8]) -> u64 {
    let digits = bytes.iter().rev();
    digits.fold(0, |number, byte| number << 8 | u64::from(*byte))
}
