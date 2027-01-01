//! Unpacks one file of a bundle.

use std::iter::once;

use miniz_oxide::inflate::decompress_slice_iter_to_slice;

use super::{Entry, crc32, doboz};

/// The biggest file unpacked, far above any the game merges: a component has
/// 2 GiB of memory for all it holds.
const LIMIT: u32 = 256 << 20;

/// The most a file shrinks: deflate's 258 bytes for 2 bits. No other method
/// here goes that far.
const RATIO: usize = 1032;

/// Unpacks a file from its bytes in the bundle, `entry.packed` of them at
/// `entry.offset`. They must unpack to `entry.size` bytes exactly.
///
/// A wrong `entry.crc` is no error: the game does not check it, and mods edited
/// in place with bundle-explorer have the old one. Who wants to know compares it
/// with the [`crc32`] of what this returns.
pub fn unpack(entry: &Entry, packed: &[u8]) -> Result<Vec<u8>, String> {
    let path = &entry.path;
    let damaged = || format!("{path} cannot be read: it is damaged");
    if packed.len() != entry.packed as usize {
        return Err(damaged());
    }
    if entry.size > LIMIT {
        return Err(format!("{path} cannot be read: it is too big"));
    }
    let size = entry.size as usize;
    // W3ModWorkbench (MIT) met files kept as they are whose row says LZ4.
    if packed.len() == size && (entry.compression == 0 || crc32(packed) == entry.crc) {
        return Ok(packed.to_vec());
    }
    // Before any memory is taken for it.
    if size / RATIO > packed.len() {
        return Err(damaged());
    }
    let mut out = vec![0; size];
    let length = match entry.compression {
        0 => None,
        1 => decompress_slice_iter_to_slice(&mut out, once(packed), true, false).ok(),
        2 => snap::raw::Decoder::new().decompress(packed, &mut out).ok(),
        3 => doboz::decompress(packed, &mut out),
        4 | 5 => lz4_flex::block::decompress_into(packed, &mut out).ok(),
        other => {
            return Err(format!(
                "{path} cannot be read: it is packed in an unknown way ({other})"
            ));
        }
    };
    if length != Some(size) {
        return Err(damaged());
    }
    Ok(out)
}
