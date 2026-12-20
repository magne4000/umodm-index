//! DCX envelopes: the DFLT (zlib) and ZSTD forms Elden Ring's regulation
//! uses. KRAK (Oodle Kraken) is recognised and refused: Oodle is proprietary
//! and has no pure-Rust implementation.
//!
//! Header (big-endian, 0x4C bytes, SoulsFormatsNEXT `DCX.cs`):
//! `DCX\0`, version (0x11000), 0x18, 0x24, 0x44, 0x4C, `DCS\0`,
//! uncompressed size, compressed size, `DCP\0`, format (`DFLT`/`ZSTD`/`KRAK`),
//! 0x20, level byte + 3 zero bytes, u32 0, one more byte (DFLT `unk38`) + 3
//! zero bytes, u32 0, 0x00010100, `DCA\0`, 8; the payload starts at 0x4C.

use ruzstd::encoding::{CompressionLevel, FrameCompressor, Matcher, Sequence};

use super::Error;
use super::bytes::{Reader, Writer};

const WHAT: &str = "DCX";
const HEADER_LEN: usize = 0x4C;
/// Refuse to inflate beyond this: a call runs under a 2 GiB memory cap and
/// Elden Ring's regulation decompresses to a few tens of MiB.
const MAX_UNCOMPRESSED: usize = 1 << 30;

/// How a DCX envelope compresses its payload, with the header bytes that
/// vary between files so they can be written back unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compression {
    /// `DCX_DFLT`: a zlib stream. Elden Ring's regulation used this through
    /// 1.10 with the `DCX_DFLT_11000_44_9_15` header values
    /// ([`Compression::ER_DFLT`]).
    Deflate {
        /// Header word at 0x04 (`0x11000` or `0x10000`).
        unk04: u32,
        /// Header word at 0x10 (`0x44` or `0x24`).
        unk10: u32,
        /// Header word at 0x14 (`0x4C` or `0x2C`).
        unk14: u32,
        /// zlib level, header byte 0x30; also the level used to recompress.
        level: u8,
        /// Header byte 0x38 (15 in Elden Ring, 0 elsewhere).
        unk38: u8,
    },
    /// `DCX_ZSTD`: one Zstandard frame. Elden Ring's regulation uses this
    /// from 1.12.1 (Shadow of the Erdtree) on.
    Zstd {
        /// Header byte 0x30, kept as found. Decoding does not depend on it;
        /// this crate always recompresses at its own (single) level.
        level: u8,
    },
}

impl Compression {
    /// The `DCX_DFLT_11000_44_9_15` preset Smithbox labels as Elden Ring's.
    pub const ER_DFLT: Self = Self::Deflate {
        unk04: 0x11000,
        unk10: 0x44,
        unk14: 0x4C,
        level: 9,
        unk38: 15,
    };
}

/// Unwraps a DCX envelope. Bytes after the payload (block padding) are ignored.
pub(crate) fn decompress(data: &[u8]) -> Result<(Compression, Vec<u8>), Error> {
    let r = Reader::new(data, true, WHAT);
    r.expect(0, b"DCX\0")?;
    let format = r.bytes(0x28, 4)?;
    match format {
        b"DFLT" | b"ZSTD" => {}
        b"KRAK" => return Err(Error::Oodle),
        other => {
            return Err(Error::Unsupported(format!(
                "DCX format {:?}",
                String::from_utf8_lossy(other)
            )));
        }
    }
    let unk04 = r.u32(0x04)?;
    r.expect_u32(0x08, 0x18)?;
    r.expect_u32(0x0C, 0x24)?;
    let unk10 = r.u32(0x10)?;
    let unk14 = r.u32(0x14)?;
    r.expect(0x18, b"DCS\0")?;
    let uncompressed = r.u32(0x1C)? as usize;
    let compressed = r.u32(0x20)? as usize;
    r.expect(0x24, b"DCP\0")?;
    r.expect_u32(0x2C, 0x20)?;
    let level = r.u8(0x30)?;
    r.expect(0x31, &[0; 7])?;
    let unk38 = r.u8(0x38)?;
    r.expect(0x39, &[0; 7])?;
    r.expect_u32(0x40, 0x0001_0100)?;
    r.expect(0x44, b"DCA\0")?;
    r.expect_u32(0x48, 8)?;
    if uncompressed > MAX_UNCOMPRESSED {
        return Err(Error::TooLarge(format!(
            "DCX payload of {uncompressed} bytes exceeds the {MAX_UNCOMPRESSED}-byte limit"
        )));
    }
    let payload = r.bytes(HEADER_LEN, compressed)?;

    let (compression, out) = if format == b"DFLT" {
        let out = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(payload, uncompressed)
            .map_err(|e| Error::format(WHAT, format!("zlib: {e}")))?;
        (
            Compression::Deflate {
                unk04,
                unk10,
                unk14,
                level,
                unk38,
            },
            out,
        )
    } else {
        if (unk04, unk10, unk14, unk38) != (0x11000, 0x44, 0x4C, 0) {
            return Err(Error::format(WHAT, "unexpected ZSTD header values".into()));
        }
        let mut out = vec![0; uncompressed];
        let written = ruzstd::decoding::FrameDecoder::new()
            .decode_all(payload, &mut out)
            .map_err(|e| Error::format(WHAT, format!("zstd: {e}")))?;
        out.truncate(written);
        (Compression::Zstd { level }, out)
    };
    if out.len() != uncompressed {
        return Err(Error::format(
            WHAT,
            format!("payload is {} bytes, header says {uncompressed}", out.len()),
        ));
    }
    Ok((compression, out))
}

/// Wraps `data` in a DCX envelope of the given kind.
pub(crate) fn compress(data: &[u8], compression: &Compression) -> Result<Vec<u8>, Error> {
    let (format, unk04, unk10, unk14, level, unk38, payload) = match *compression {
        Compression::Deflate {
            unk04,
            unk10,
            unk14,
            level,
            unk38,
        } => {
            let payload = miniz_oxide::deflate::compress_to_vec_zlib(data, level.min(10));
            (b"DFLT", unk04, unk10, unk14, level, unk38, payload)
        }
        Compression::Zstd { level } => {
            (b"ZSTD", 0x11000, 0x44, 0x4C, level, 0, zstd_compress(data))
        }
    };
    let uncompressed = super::bytes::to_u32(data.len(), WHAT, "uncompressed size")?;
    let compressed = super::bytes::to_u32(payload.len(), WHAT, "compressed size")?;
    let mut w = Writer::new(true);
    w.bytes(b"DCX\0");
    w.u32(unk04);
    w.u32(0x18);
    w.u32(0x24);
    w.u32(unk10);
    w.u32(unk14);
    w.bytes(b"DCS\0");
    w.u32(uncompressed);
    w.u32(compressed);
    w.bytes(b"DCP\0");
    w.bytes(format);
    w.u32(0x20);
    w.u8(level);
    w.zeros(7);
    w.u8(unk38);
    w.zeros(7);
    w.u32(0x0001_0100);
    w.bytes(b"DCA\0");
    w.u32(8);
    w.bytes(&payload);
    if matches!(compression, Compression::Zstd { .. }) {
        // SoulsFormatsNEXT pads ZSTD (and KRAK) envelopes to 16 bytes.
        w.pad(0x10);
    }
    Ok(w.buf)
}

/// Window and block size of the frames written: SoulsFormatsNEXT and
/// Smithbox write DCX ZSTD with `ZSTD_c_windowLog = 16` and no content size,
/// so this crate stays within what the game is known to read.
const ZSTD_WINDOW: usize = 1 << 16;

fn zstd_compress(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut compressor =
        FrameCompressor::new_with_matcher(WindowMatcher::default(), CompressionLevel::Fastest);
    compressor.set_source(data);
    compressor.set_drain(&mut out);
    compressor.compress();
    drop(compressor);
    out
}

/// A greedy LZ77 matcher over a 64 KiB window, with 64 KiB blocks
/// (a block may not exceed the window). ruzstd's own matcher is fixed at a
/// 128 KiB window.
///
/// It runs in a sandbox that counts every instruction (a regulation of some
/// 55 MiB must encode well within umodm's per-call budget), so it keeps its
/// hash table across blocks, indexes only a match's first and last positions,
/// as zstd's fast strategy does, and compares 8 bytes at a time.
#[derive(Default)]
struct WindowMatcher {
    /// Up to `ZSTD_WINDOW` bytes of earlier blocks, then the last committed block.
    history: Vec<u8>,
    /// The absolute position of `history[0]` in the input.
    base: usize,
    /// Where the last committed block starts in `history`.
    block_start: usize,
    /// Hash of 4 bytes -> last absolute position + 1 (0 = empty).
    table: Vec<u32>,
    spare: Option<Vec<u8>>,
}

const MIN_MATCH: usize = 4;
const HASH_BITS: u32 = 16;

/// The 4 bytes at `at`, as one load.
fn read4(history: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(history[at..at + 4].try_into().expect("4 bytes"))
}

fn hash4(v: u32) -> usize {
    (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
}

/// How many bytes from `from` equal those from `pos` (`from < pos`), up to
/// `end`.
fn common_len(history: &[u8], from: usize, pos: usize, end: usize) -> usize {
    let max = end - pos;
    let word = |at: usize| u64::from_le_bytes(history[at..at + 8].try_into().expect("8 bytes"));
    let mut len = 0;
    while len + 8 <= max {
        let differ = word(from + len) ^ word(pos + len);
        if differ != 0 {
            return len + (differ.trailing_zeros() / 8) as usize;
        }
        len += 8;
    }
    while len < max && history[from + len] == history[pos + len] {
        len += 1;
    }
    len
}

impl WindowMatcher {
    /// Indexes the 4 bytes at `history[at..]`.
    fn index(&mut self, at: usize) {
        self.table[hash4(read4(&self.history, at))] = (self.base + at) as u32 + 1;
    }
}

impl Matcher for WindowMatcher {
    fn get_next_space(&mut self) -> Vec<u8> {
        let mut space = self.spare.take().unwrap_or_default();
        space.clear();
        space.resize(ZSTD_WINDOW, 0);
        space
    }

    fn get_last_space(&mut self) -> &[u8] {
        &self.history[self.block_start..]
    }

    fn commit_space(&mut self, space: Vec<u8>) {
        if self.history.len() > ZSTD_WINDOW {
            let gone = self.history.len() - ZSTD_WINDOW;
            self.history.drain(..gone);
            self.base += gone;
        }
        self.block_start = self.history.len();
        self.history.extend_from_slice(&space);
        self.spare = Some(space);
    }

    fn skip_matching(&mut self) {}

    fn start_matching(&mut self, mut handle_sequence: impl for<'a> FnMut(Sequence<'a>)) {
        let end = self.history.len();
        if self.table.is_empty() {
            self.table.resize(1 << HASH_BITS, 0);
        }
        // The last positions of the block before could not be indexed
        // without this block's bytes.
        for at in self.block_start.saturating_sub(MIN_MATCH - 1)..self.block_start {
            if at + MIN_MATCH <= end {
                self.index(at);
            }
        }
        let mut pos = self.block_start;
        let mut literals_start = pos;
        while pos + MIN_MATCH <= end {
            let here = read4(&self.history, pos);
            let h = hash4(here);
            let candidate = self.table[h] as usize;
            self.table[h] = (self.base + pos) as u32 + 1;
            // A candidate before the history's start has left the window.
            if let Some(from) = candidate.checked_sub(self.base + 1) {
                let offset = pos - from;
                if offset < ZSTD_WINDOW && read4(&self.history, from) == here {
                    let len = MIN_MATCH
                        + common_len(&self.history, from + MIN_MATCH, pos + MIN_MATCH, end);
                    handle_sequence(Sequence::Triple {
                        literals: &self.history[literals_start..pos],
                        offset,
                        match_len: len,
                    });
                    let match_end = pos + len;
                    // The match's next and last positions, as zstd's fast
                    // strategy indexes them.
                    for at in [pos + 1, pos + 2, match_end - 2, match_end - 1] {
                        if at > pos && at + MIN_MATCH <= end {
                            self.index(at);
                        }
                    }
                    pos = match_end;
                    literals_start = pos;
                    continue;
                }
            }
            // Through long runs without a match, as zstd's fast strategy,
            // look less often: one position in 2 after 64 literals, and so on.
            pos += 1 + ((pos - literals_start) >> 6);
        }
        handle_sequence(Sequence::Literals {
            literals: &self.history[literals_start..],
        });
    }

    fn reset(&mut self, _level: CompressionLevel) {
        self.history.clear();
        self.base = 0;
        self.block_start = 0;
        self.table.clear();
    }

    fn window_size(&self) -> u64 {
        ZSTD_WINDOW as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        // Repetitive enough to compress, varied enough to need real matches,
        // and longer than two blocks so matches cross block boundaries.
        let mut v = Vec::new();
        let mut x = 1u32;
        for i in 0..200_000u32 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            v.push(if i % 7 < 4 {
                (i % 251) as u8
            } else {
                (x >> 24) as u8
            });
        }
        v
    }

    #[test]
    fn zstd_envelope_round_trips_and_compresses() {
        let data = sample();
        let packed = compress(&data, &Compression::Zstd { level: 15 }).unwrap();
        assert!(packed.len() < data.len());
        assert_eq!(packed.len() % 16, 0);
        let (c, out) = decompress(&packed).unwrap();
        assert_eq!(c, Compression::Zstd { level: 15 });
        assert_eq!(out, data);
    }

    #[test]
    fn zstd_frame_declares_a_64k_window_and_no_content_size() {
        let frame = zstd_compress(&sample());
        assert_eq!(&frame[..4], &[0x28, 0xB5, 0x2F, 0xFD]);
        // Frame_Header_Descriptor: no FCS, not single-segment, no checksum, no dict.
        assert_eq!(frame[4], 0);
        // Window_Descriptor: exponent 6, mantissa 0 -> 2^(10+6).
        assert_eq!(frame[5], 6 << 3);
    }

    #[test]
    fn deflate_envelope_round_trips_with_its_header_values() {
        let data = sample();
        let packed = compress(&data, &Compression::ER_DFLT).unwrap();
        assert_eq!(&packed[0x4C..0x4E], &[0x78, 0xDA]);
        let (c, out) = decompress(&packed).unwrap();
        assert_eq!(c, Compression::ER_DFLT);
        assert_eq!(out, data);
    }

    #[test]
    fn kraken_is_refused_as_oodle() {
        let mut packed = compress(b"abc", &Compression::Zstd { level: 0 }).unwrap();
        packed[0x28..0x2C].copy_from_slice(b"KRAK");
        assert!(matches!(decompress(&packed), Err(Error::Oodle)));
    }
}
