//! A tiny LSPK v15/v16/v18 writer for the tests, after LSLib's
//! `PackageWriter_V15` (NOTES.md): signature and header, the files padded to
//! 64 bytes with 0xAD, then the LZ4-compressed file list, then the header
//! rewritten with the list's place.

use std::io::Write;

use crate::bg3pak::Compression;

pub(crate) struct TestFile {
    pub path: String,
    pub data: Vec<u8>,
    pub method: Compression,
    /// Archive part the entry claims; its bytes are written to the pak anyway.
    pub part: u8,
    /// Write a deletion entry instead of the file.
    pub deleted: bool,
    pub flags_override: Option<u8>,
    pub uncompressed_override: Option<u64>,
}

impl TestFile {
    pub fn new(path: &str, data: &[u8], method: Compression) -> Self {
        TestFile {
            path: path.to_owned(),
            data: data.to_vec(),
            method,
            part: 0,
            deleted: false,
            flags_override: None,
            uncompressed_override: None,
        }
    }
}

struct Entry {
    path: String,
    offset: u64,
    size_on_disk: u64,
    uncompressed: u64,
    part: u8,
    flags: u8,
}

fn compress(method: Compression, data: &[u8]) -> Vec<u8> {
    match method {
        Compression::None => data.to_vec(),
        Compression::Zlib => miniz_oxide::deflate::compress_to_vec_zlib(data, 6),
        Compression::Lz4 => lz4_flex::block::compress(data),
        Compression::Zstd => {
            ruzstd::encoding::compress_to_vec(data, ruzstd::encoding::CompressionLevel::Fastest)
        }
    }
}

fn method_flags(method: Compression) -> u8 {
    match method {
        Compression::None => 0,
        // Method in the low nibble, LSCompressionLevel.Default (0x20) above.
        Compression::Zlib => 0x21,
        Compression::Lz4 => 0x22,
        Compression::Zstd => 0x23,
    }
}

pub(crate) fn build(version: u32, files: &[TestFile], solid: bool) -> Vec<u8> {
    let header_len: usize = if version == 15 { 38 } else { 40 };
    let mut out = vec![0u8; header_len];
    out[..4].copy_from_slice(b"LSPK");
    let mut entries = Vec::new();

    if solid {
        // One LZ4 frame from the data offset; entries split its bytes after
        // the 7-byte frame header in list order (LSLib's UnpackSolidSegment).
        let mut enc = lz4_flex::frame::FrameEncoder::new(Vec::new());
        for f in files {
            enc.write_all(&f.data).unwrap();
        }
        let frame = enc.finish().unwrap();
        assert_eq!(frame[..4], [0x04, 0x22, 0x4d, 0x18]);
        let body = (frame.len() - 7) as u64;
        let share = body / files.len().max(1) as u64;
        let mut offset = (header_len + 7) as u64;
        for (i, f) in files.iter().enumerate() {
            let size = if i + 1 == files.len() {
                body - share * i as u64
            } else {
                share
            };
            entries.push(Entry {
                path: f.path.clone(),
                offset,
                size_on_disk: size,
                uncompressed: f.data.len() as u64,
                part: f.part,
                flags: 0x22,
            });
            offset += size;
        }
        out.extend_from_slice(&frame);
    } else {
        for f in files {
            if f.deleted {
                entries.push(Entry {
                    path: f.path.clone(),
                    offset: 0xbeef_dead_beef,
                    size_on_disk: 0,
                    uncompressed: 0,
                    part: f.part,
                    flags: 0,
                });
                continue;
            }
            let packed = compress(f.method, &f.data);
            entries.push(Entry {
                path: f.path.clone(),
                offset: out.len() as u64,
                size_on_disk: packed.len() as u64,
                uncompressed: f.uncompressed_override.unwrap_or(match f.method {
                    Compression::None => 0,
                    _ => f.data.len() as u64,
                }),
                part: f.part,
                flags: f.flags_override.unwrap_or(method_flags(f.method)),
            });
            out.extend_from_slice(&packed);
            // WritePadding: v16+ aligns relative to the end of the header.
            let align_to = if version >= 16 {
                out.len() - header_len
            } else {
                out.len()
            };
            out.resize(out.len() + (64 - align_to % 64) % 64, 0xad);
        }
    }

    let mut list = Vec::new();
    for e in &entries {
        let mut name = [0u8; 256];
        name[..e.path.len()].copy_from_slice(e.path.as_bytes());
        list.extend_from_slice(&name);
        if version == 18 {
            list.extend_from_slice(&(e.offset as u32).to_le_bytes());
            list.extend_from_slice(&((e.offset >> 32) as u16).to_le_bytes());
            list.push(e.part);
            list.push(e.flags);
            list.extend_from_slice(&(e.size_on_disk as u32).to_le_bytes());
            list.extend_from_slice(&(e.uncompressed as u32).to_le_bytes());
        } else {
            list.extend_from_slice(&e.offset.to_le_bytes());
            list.extend_from_slice(&e.size_on_disk.to_le_bytes());
            list.extend_from_slice(&e.uncompressed.to_le_bytes());
            list.extend_from_slice(&u32::from(e.part).to_le_bytes());
            list.extend_from_slice(&u32::from(e.flags).to_le_bytes());
            list.extend_from_slice(&0u32.to_le_bytes()); // Crc
            list.extend_from_slice(&0u32.to_le_bytes()); // Unknown2
        }
    }
    let packed = lz4_flex::block::compress(&list);
    let list_offset = out.len() as u64;
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
    out.extend_from_slice(&packed);
    let list_size = 8 + packed.len() as u32;

    let mut header = Vec::with_capacity(header_len - 4);
    header.extend_from_slice(&version.to_le_bytes());
    header.extend_from_slice(&list_offset.to_le_bytes());
    header.extend_from_slice(&list_size.to_le_bytes());
    header.push(if solid { 0x04 } else { 0 });
    header.push(0); // Priority
    header.extend_from_slice(&[0; 16]); // Md5
    if version >= 16 {
        header.extend_from_slice(&1u16.to_le_bytes()); // NumParts
    }
    out[4..header_len].copy_from_slice(&header);
    out
}
