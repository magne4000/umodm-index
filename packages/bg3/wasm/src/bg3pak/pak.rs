//! LSPK paks, versions 15, 16 and 18: header, file list, and the meta.lsx
//! entry. Layouts follow LSLib's `PackageFormat.cs` and `PackageReader.cs`
//! (NOTES.md).

use std::borrow::Cow;
use std::fmt;
use std::io::{self, Read};

use crate::bg3pak::meta::{ModMeta, is_larian_folder, parse_meta_lsx};
use crate::bg3pak::{Error, Result};

const SIGNATURE: &[u8; 4] = b"LSPK";
/// Bytes of the pak's start that [`parse_header`] needs: the signature and
/// the v16/v18 header (v15's is 2 bytes shorter).
pub const HEADER_LEN: usize = 40;
/// The largest meta.lsx this crate decompresses. Real ones are a few KiB;
/// the cap keeps a corrupt size from exhausting the 2 GiB sandbox.
pub const MAX_META_SIZE: u64 = 16 << 20;
/// `PackageFlags.Solid`: every file is in one LZ4 frame.
const FLAG_SOLID: u8 = 0x04;
/// `PackagedFileInfo.IsDeletion`: the low 48 bits of the offset.
const DELETED: u64 = 0xbeef_dead_beef;
/// An LZ4 block never expands its input by more than this.
const LZ4_MAX_RATIO: u64 = 255;
const ENTRY15_LEN: usize = 296;
const ENTRY18_LEN: usize = 272;
const NAME_LEN: usize = 256;

/// The pak header (`LSPKHeader15`/`LSPKHeader16` after the `LSPK`
/// signature).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PakHeader {
    pub version: u32,
    pub file_list_offset: u64,
    /// The file list's bytes, its 8-byte prefix included.
    pub file_list_size: u32,
    pub flags: u8,
    pub priority: u8,
    pub md5: [u8; 16],
    /// Archive parts (`<name>_N.pak`); 1 for v15, which has no field.
    pub num_parts: u16,
}

impl PakHeader {
    pub fn is_solid(&self) -> bool {
        self.flags & FLAG_SOLID != 0
    }

    /// Where file data starts: just after the header (LSLib's `DataOffset`
    /// for v11+).
    pub fn data_offset(&self) -> u64 {
        if self.version == 15 { 4 + 34 } else { 4 + 36 }
    }

    fn entry_len(&self) -> usize {
        if self.version == 18 {
            ENTRY18_LEN
        } else {
            ENTRY15_LEN
        }
    }
}

/// How an entry's bytes are compressed: the low nibble of its flags
/// (LSLib's `CompressionFlags`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    None,
    /// A zlib stream (RFC 1950).
    Zlib,
    /// A raw LZ4 block, no frame.
    Lz4,
    /// A zstd frame.
    Zstd,
}

impl Compression {
    fn from_flags(flags: u32) -> Result<Self> {
        match flags & 0x0f {
            0 => Ok(Compression::None),
            1 => Ok(Compression::Zlib),
            2 => Ok(Compression::Lz4),
            3 => Ok(Compression::Zstd),
            m => Err(Error::UnsupportedCompression(m)),
        }
    }
}

/// One file of the pak's file list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PakEntry {
    /// The file's path in the pak, `/`-separated.
    pub path: String,
    /// Offset of its bytes in its archive part.
    pub offset: u64,
    pub size_on_disk: u64,
    /// 0 when stored uncompressed.
    pub uncompressed_size: u64,
    pub archive_part: u32,
    /// Compression method (low nibble) and level (high nibble).
    pub flags: u32,
}

impl PakEntry {
    pub fn compression(&self) -> Result<Compression> {
        Compression::from_flags(self.flags)
    }

    /// A tombstone that deletes the file from earlier paks; it has no bytes.
    pub fn is_deletion(&self) -> bool {
        self.offset & 0x0000_ffff_ffff_ffff == DELETED
    }
}

/// How a meta.lsx's fetched bytes are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Storage {
    /// The entry's own bytes, compressed this way.
    Plain(Compression),
    /// A solid pak's LZ4 frame; the meta.lsx starts `skip` bytes into its
    /// output.
    Solid { skip: u64 },
}

/// The bytes a host must fetch for a meta.lsx, and how to decode them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaLocation {
    /// `Mods/<Folder>/meta.lsx`, as the pak spells it.
    pub path: String,
    /// The `<Folder>` of the path.
    pub folder: String,
    /// The archive part holding the bytes: 0 is the pak itself, N is
    /// `<name>_N.pak`.
    pub archive_part: u32,
    pub offset: u64,
    pub len: u64,
    pub storage: Storage,
    /// The meta.lsx's size once decoded (an upper bound for zlib and zstd).
    pub size: u64,
}

/// Parses the pak header from the pak's first bytes ([`HEADER_LEN`] suffice).
pub fn parse_header(head: &[u8]) -> Result<PakHeader> {
    if head.len() >= 4 && &head[..4] != SIGNATURE {
        return Err(Error::NotAPak);
    }
    need(head, 8, "pak header")?;
    let version = u32_at(head, 4);
    let len = match version {
        15 => 38,
        16 | 18 => 40,
        v => return Err(Error::UnsupportedVersion(v)),
    };
    need(head, len, "pak header")?;
    let mut md5 = [0; 16];
    md5.copy_from_slice(&head[22..38]);
    Ok(PakHeader {
        version,
        file_list_offset: u64_at(head, 8),
        file_list_size: u32_at(head, 16),
        flags: head[20],
        priority: head[21],
        md5,
        num_parts: if version == 15 { 1 } else { u16_at(head, 38) },
    })
}

/// Parses the file list: the `header.file_list_size` bytes at
/// `header.file_list_offset`. It is a file count, a compressed size, then
/// one LZ4 block of fixed-size entries.
pub fn parse_file_list(header: &PakHeader, list: &[u8]) -> Result<Vec<PakEntry>> {
    need(list, 8, "file list")?;
    let count = u64::from(u32_at(list, 0));
    let packed_len = u64::from(u32_at(list, 4));
    let packed = slice(list, 8, packed_len, "file list")?;
    let entry_len = header.entry_len();
    let unpacked_len = count * entry_len as u64;
    if unpacked_len > packed_len * LZ4_MAX_RATIO + 16 {
        return Err(Error::Corrupt(format!(
            "{count} file entries cannot come from a {packed_len}-byte LZ4 block"
        )));
    }
    let mut unpacked = vec![0; unpacked_len as usize];
    let got = lz4_flex::block::decompress_into(packed, &mut unpacked)
        .map_err(|e| Error::Corrupt(format!("file list: {e}")))?;
    if got as u64 != unpacked_len {
        return Err(Error::Corrupt(format!(
            "file list unpacks to {got} bytes, not {unpacked_len}"
        )));
    }
    Ok(unpacked
        .chunks_exact(entry_len)
        .map(|e| parse_entry(header.version, e))
        .collect())
}

fn parse_entry(version: u32, e: &[u8]) -> PakEntry {
    let name = &e[..NAME_LEN];
    let name = &name[..name.iter().position(|&c| c == 0).unwrap_or(NAME_LEN)];
    let path = String::from_utf8_lossy(name).into_owned();
    if version == 18 {
        PakEntry {
            path,
            offset: u64::from(u32_at(e, 256)) | u64::from(u16_at(e, 260)) << 32,
            archive_part: u32::from(e[262]),
            flags: u32::from(e[263]),
            size_on_disk: u64::from(u32_at(e, 264)),
            uncompressed_size: u64::from(u32_at(e, 268)),
        }
    } else {
        PakEntry {
            path,
            offset: u64_at(e, 256),
            size_on_disk: u64_at(e, 264),
            uncompressed_size: u64_at(e, 272),
            archive_part: u32_at(e, 280),
            // LSLib reads the 32-bit field into a byte-sized enum.
            flags: u32_at(e, 284) & 0xff,
        }
    }
}

/// The `Mods/<Folder>/meta.lsx` of a path, if it is one.
fn meta_folder(path: &str) -> Option<&str> {
    let mut parts = path.split(['/', '\\']);
    let (mods, folder, file) = (parts.next()?, parts.next()?, parts.next()?);
    (parts.next().is_none()
        && mods.eq_ignore_ascii_case("Mods")
        && file.eq_ignore_ascii_case("meta.lsx")
        && !folder.is_empty())
    .then_some(folder)
}

/// Picks the pak's module meta.lsx among its `Mods/<Folder>/meta.lsx`
/// entries. A pak may carry several (one may override a Larian module's
/// meta); this prefers folders that are not Larian modules, then, like
/// BG3ModManager, the first whose folder the pak's file name (`pak_name`)
/// contains, then the first in file-list order.
pub fn find_meta<'a>(entries: &'a [PakEntry], pak_name: Option<&str>) -> Option<&'a PakEntry> {
    let candidates: Vec<(&PakEntry, &str)> = entries
        .iter()
        .filter(|e| !e.is_deletion())
        .filter_map(|e| meta_folder(&e.path).map(|f| (e, f)))
        .collect();
    let mods: Vec<_> = candidates
        .iter()
        .filter(|(_, f)| !is_larian_folder(f))
        .copied()
        .collect();
    let pool = if mods.is_empty() { candidates } else { mods };
    pak_name
        .and_then(|name| pool.iter().find(|(_, f)| name.contains(f)))
        .or(pool.first())
        .map(|&(e, _)| e)
}

/// Finds the meta.lsx in the file list and says which bytes to fetch for
/// it; `None` when the pak has none (an override pak).
pub fn locate_meta(
    header: &PakHeader,
    list: &[u8],
    pak_name: Option<&str>,
) -> Result<Option<MetaLocation>> {
    locate_among(header, &parse_file_list(header, list)?, pak_name)
}

/// [`locate_meta`], in the file list's `entries`.
fn locate_among(
    header: &PakHeader,
    entries: &[PakEntry],
    pak_name: Option<&str>,
) -> Result<Option<MetaLocation>> {
    let Some(entry) = find_meta(entries, pak_name) else {
        return Ok(None);
    };
    let folder = meta_folder(&entry.path).unwrap_or_default().to_owned();
    let loc = if header.is_solid() {
        // LSLib's UnpackSolidSegment: one LZ4 frame from the data offset to
        // the end of the last file; files follow each other in list order.
        let end = entries
            .iter()
            .map(|e| e.offset.saturating_add(e.size_on_disk))
            .max()
            .unwrap_or(0);
        let start = header.data_offset();
        let skip = entries
            .iter()
            .take_while(|e| !std::ptr::eq(*e, entry))
            .map(|e| e.uncompressed_size)
            .sum();
        MetaLocation {
            path: entry.path.clone(),
            folder,
            archive_part: 0,
            offset: start,
            len: end.checked_sub(start).ok_or_else(|| {
                Error::Corrupt("solid pak's files end before its data starts".into())
            })?,
            storage: Storage::Solid { skip },
            size: entry.uncompressed_size,
        }
    } else {
        let compression = entry.compression()?;
        MetaLocation {
            path: entry.path.clone(),
            folder,
            archive_part: entry.archive_part,
            offset: entry.offset,
            len: entry.size_on_disk,
            storage: Storage::Plain(compression),
            size: match compression {
                Compression::None => entry.size_on_disk,
                _ => entry.uncompressed_size,
            },
        }
    };
    if loc.size > MAX_META_SIZE {
        return Err(Error::Meta(format!(
            "{} is {} bytes, over the {MAX_META_SIZE}-byte cap",
            loc.path, loc.size
        )));
    }
    Ok(Some(loc))
}

/// Decodes and parses the meta.lsx from the `loc.len` bytes at
/// `loc.offset` of archive part `loc.archive_part`.
pub fn decode_meta(loc: &MetaLocation, bytes: &[u8]) -> Result<ModMeta> {
    let data = slice(bytes, 0, loc.len, "meta.lsx bytes")?;
    let xml: Cow<'_, [u8]> = match loc.storage {
        Storage::Plain(Compression::None) => Cow::Borrowed(data),
        Storage::Plain(Compression::Lz4) => {
            let mut out = vec![0; loc.size as usize];
            let got = lz4_flex::block::decompress_into(data, &mut out)
                .map_err(|e| Error::Corrupt(format!("{}: {e}", loc.path)))?;
            if got as u64 != loc.size {
                return Err(Error::Corrupt(format!(
                    "{} unpacks to {got} bytes, not {}",
                    loc.path, loc.size
                )));
            }
            Cow::Owned(out)
        }
        Storage::Plain(Compression::Zlib) => Cow::Owned(
            miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(data, MAX_META_SIZE as usize)
                .map_err(|e| Error::Corrupt(format!("{}: zlib: {e:?}", loc.path)))?,
        ),
        Storage::Plain(Compression::Zstd) => {
            let decoder = ruzstd::decoding::StreamingDecoder::new(data)
                .map_err(|e| Error::Corrupt(format!("{}: zstd: {e}", loc.path)))?;
            Cow::Owned(read_capped(decoder, &loc.path)?)
        }
        Storage::Solid { skip } => {
            let mut frame = lz4_flex::frame::FrameDecoder::new(data);
            let skipped = io::copy(&mut (&mut frame).take(skip), &mut io::sink())
                .map_err(|e| Error::Corrupt(format!("solid frame: {e}")))?;
            if skipped != skip {
                return Err(Error::Corrupt(
                    "solid frame ends before the meta.lsx".into(),
                ));
            }
            let mut out = vec![0; loc.size as usize];
            frame
                .read_exact(&mut out)
                .map_err(|e| Error::Corrupt(format!("solid frame: {}: {e}", loc.path)))?;
            Cow::Owned(out)
        }
    };
    let mut meta = parse_meta_lsx(&xml)?;
    if meta.folder.is_empty() {
        meta.folder = loc.folder.clone();
    }
    Ok(meta)
}

fn read_capped(reader: impl Read, path: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    reader
        .take(MAX_META_SIZE + 1)
        .read_to_end(&mut out)
        .map_err(|e| Error::Corrupt(format!("{path}: {e}")))?;
    if out.len() as u64 > MAX_META_SIZE {
        return Err(Error::Meta(format!(
            "{path} unpacks to over {MAX_META_SIZE} bytes"
        )));
    }
    Ok(out)
}

/// Reads the module info of a whole pak in memory; `None` for a pak
/// without a `Mods/<Folder>/meta.lsx`.
pub fn read_meta(pak: &[u8]) -> Result<Option<ModMeta>> {
    let header = parse_header(&pak[..pak.len().min(HEADER_LEN)])?;
    let list = slice(
        pak,
        header.file_list_offset,
        u64::from(header.file_list_size),
        "file list",
    )?;
    let Some(loc) = locate_meta(&header, list, None)? else {
        return Ok(None);
    };
    if loc.archive_part != 0 {
        return Err(Error::OtherPart(loc.archive_part));
    }
    decode_meta(&loc, slice(pak, loc.offset, loc.len, "meta.lsx")?).map(Some)
}

/// Whether the entry at `path` has the Script Extender run the scripts beside
/// it: `Mods/<Folder>/ScriptExtender/Config.json` (NOTES.md).
fn is_script_config(path: &str) -> bool {
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    matches!(parts[..], [mods, _, extender, file]
        if mods.eq_ignore_ascii_case("Mods")
            && extender.eq_ignore_ascii_case("ScriptExtender")
            && file.eq_ignore_ascii_case("Config.json"))
}

/// What a pak says of itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PakInfo {
    /// Whether it holds scripts, which the Script Extender alone runs.
    pub scripts: bool,
    /// Its module's info, or why its meta.lsx cannot be read.
    pub meta: Result<Option<ModMeta>>,
}

/// Reads what a pak says of itself through `fetch(part, offset, len)`, which
/// returns `len` bytes at `offset` of archive part `part` (0: the pak, N:
/// `<name>_N.pak`), fewer only where the file ends. Three fetches: the
/// header, the file list, the meta.lsx bytes. `pak_name` is the pak's file
/// name, used to choose among several meta.lsx ([`find_meta`]).
pub fn read_info_from<F, E>(pak_name: Option<&str>, mut fetch: F) -> Result<PakInfo>
where
    F: FnMut(u32, u64, u64) -> Result<Vec<u8>, E>,
    E: fmt::Display,
{
    let mut get =
        |part, offset, len| fetch(part, offset, len).map_err(|e| Error::Fetch(e.to_string()));
    let header = parse_header(&get(0, 0, HEADER_LEN as u64)?)?;
    let list = get(0, header.file_list_offset, u64::from(header.file_list_size))?;
    let entries = parse_file_list(&header, &list)?;
    let meta = locate_among(&header, &entries, pak_name).and_then(|loc| {
        let Some(loc) = loc else {
            return Ok(None);
        };
        let bytes = get(loc.archive_part, loc.offset, loc.len)?;
        decode_meta(&loc, &bytes).map(Some)
    });
    let scripts = |entry: &PakEntry| !entry.is_deletion() && is_script_config(&entry.path);
    Ok(PakInfo {
        scripts: entries.iter().any(scripts),
        meta,
    })
}

fn slice<'a>(b: &'a [u8], offset: u64, len: u64, what: &'static str) -> Result<&'a [u8]> {
    let end = offset.checked_add(len).ok_or(Error::Truncated {
        what,
        need: u64::MAX,
        have: b.len() as u64,
    })?;
    if end > b.len() as u64 {
        return Err(Error::Truncated {
            what,
            need: end,
            have: b.len() as u64,
        });
    }
    Ok(&b[offset as usize..end as usize])
}

fn need(b: &[u8], len: usize, what: &'static str) -> Result<()> {
    if b.len() < len {
        return Err(Error::Truncated {
            what,
            need: len as u64,
            have: b.len() as u64,
        });
    }
    Ok(())
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bg3pak::meta::tests::META;
    use crate::bg3pak::testpak::{TestFile, build};

    const META_PATH: &str = "Mods/Waypoint/meta.lsx";

    fn expected() -> ModMeta {
        parse_meta_lsx(META.as_bytes()).unwrap()
    }

    fn files(method: Compression) -> Vec<TestFile> {
        vec![
            TestFile::new(
                "Public/Waypoint/Stats/a.txt",
                b"data a data a data a",
                method,
            ),
            TestFile::new(META_PATH, META.as_bytes(), method),
            TestFile::new("Public/Waypoint/b.lsf", &[7; 300], method),
        ]
    }

    #[test]
    fn reads_every_version_and_compression() {
        for version in [15, 16, 18] {
            for method in [
                Compression::None,
                Compression::Zlib,
                Compression::Lz4,
                Compression::Zstd,
            ] {
                let pak = build(version, &files(method), false);
                let got = read_meta(&pak).unwrap_or_else(|e| panic!("v{version} {method:?}: {e}"));
                assert_eq!(got, Some(expected()), "v{version} {method:?}");
            }
        }
    }

    #[test]
    fn reads_solid_paks() {
        for version in [15, 16, 18] {
            let pak = build(version, &files(Compression::Lz4), true);
            assert_eq!(read_meta(&pak).unwrap(), Some(expected()), "v{version}");
        }
    }

    #[test]
    fn override_pak_has_no_meta() {
        let pak = build(
            18,
            &[TestFile::new(
                "Public/Shared/Assets/x.dds",
                b"xx",
                Compression::Lz4,
            )],
            false,
        );
        assert_eq!(read_meta(&pak).unwrap(), None);
        // A meta.lsx elsewhere than Mods/<Folder>/ does not count.
        let pak = build(
            18,
            &[
                TestFile::new(
                    "Mods/Waypoint/Sub/meta.lsx",
                    META.as_bytes(),
                    Compression::Lz4,
                ),
                TestFile::new(
                    "Public/Waypoint/meta.lsx",
                    META.as_bytes(),
                    Compression::Lz4,
                ),
            ],
            false,
        );
        assert_eq!(read_meta(&pak).unwrap(), None);
        assert_eq!(read_meta(&build(18, &[], false)).unwrap(), None);
    }

    #[test]
    fn fetches_only_header_list_and_meta() {
        // A large incompressible file the reader must never fetch.
        let mut state = 0x2545_f491_u32;
        let big: Vec<u8> = (0..1 << 20)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        let mut list = files(Compression::Lz4);
        list.insert(
            1,
            TestFile::new("Public/Waypoint/big.bin", &big, Compression::None),
        );
        let pak = build(18, &list, false);

        let mut fetched = 0;
        let mut calls = 0;
        let got = read_info_from(Some("Waypoint"), |part, offset, len| {
            assert_eq!(part, 0);
            calls += 1;
            fetched += len;
            let start = (offset as usize).min(pak.len());
            let end = (offset + len).min(pak.len() as u64) as usize;
            Ok::<_, String>(pak[start..end].to_vec())
        })
        .unwrap();
        assert_eq!(got.meta, Ok(Some(expected())));
        assert!(!got.scripts);
        assert_eq!(calls, 3);
        assert!(
            fetched < 8 * 1024,
            "fetched {fetched} bytes of a {}-byte pak",
            pak.len()
        );
    }

    #[test]
    fn fetch_errors_and_parts_reach_the_caller() {
        let err = read_info_from(None, |_, _, _| Err::<Vec<u8>, _>("disk gone")).unwrap_err();
        assert_eq!(err, Error::Fetch("disk gone".into()));

        let mut list = files(Compression::Lz4);
        list[1].part = 1;
        let pak = build(18, &list, false);
        assert_eq!(read_meta(&pak).unwrap_err(), Error::OtherPart(1));
        let header = parse_header(&pak).unwrap();
        let list_bytes = &pak[header.file_list_offset as usize..];
        let loc = locate_meta(&header, list_bytes, None).unwrap().unwrap();
        assert_eq!((loc.archive_part, loc.folder.as_str()), (1, "Waypoint"));
    }

    #[test]
    fn tells_a_pak_that_has_scripts() {
        let scripts = |path: &str, deleted: bool| {
            let mut list = files(Compression::Lz4);
            list.push(TestFile {
                deleted,
                ..TestFile::new(path, b"{}", Compression::Lz4)
            });
            let pak = build(18, &list, false);
            let fetch = |_: u32, o: u64, l: u64| {
                Ok::<_, String>(pak[o as usize..(o + l).min(pak.len() as u64) as usize].to_vec())
            };
            read_info_from(None, fetch).unwrap().scripts
        };
        assert!(scripts("Mods/Waypoint/ScriptExtender/Config.json", false));
        assert!(scripts("mods/waypoint/scriptextender/config.json", false));
        assert!(!scripts("Mods/Waypoint/ScriptExtender/Config.json", true));
        assert!(!scripts("Mods/Waypoint/Config.json", false));
        assert!(!scripts(
            "Public/Mods/Waypoint/ScriptExtender/Config.json",
            false
        ));
    }

    #[test]
    fn picks_the_mod_meta_among_several() {
        let other = META
            .replace("Waypoint", "Other")
            .replace("e342ee75", "aaaaaaaa");
        let gustav = META
            .replace("Waypoint", "GustavDev")
            .replace("e342ee75", "bbbbbbbb");
        let pak = build(
            18,
            &[
                TestFile::new(
                    "Mods/GustavDev/meta.lsx",
                    gustav.as_bytes(),
                    Compression::Lz4,
                ),
                TestFile::new(META_PATH, META.as_bytes(), Compression::Lz4),
                TestFile::new("Mods/Other/meta.lsx", other.as_bytes(), Compression::Lz4),
            ],
            false,
        );
        // Larian's module folder loses to the mods' ones; the first mod wins...
        assert_eq!(read_meta(&pak).unwrap().unwrap().folder, "Waypoint");
        // ...unless the pak's name names another.
        let fetch = |_: u32, o: u64, l: u64| {
            Ok::<_, String>(pak[o as usize..(o + l).min(pak.len() as u64) as usize].to_vec())
        };
        assert_eq!(
            read_info_from(Some("Other_v2"), fetch)
                .unwrap()
                .meta
                .unwrap()
                .unwrap()
                .folder,
            "Other"
        );

        // A pak whose only meta.lsx is a Larian module's still reports it.
        let pak = build(
            18,
            &[TestFile::new(
                "Mods/GustavDev/meta.lsx",
                gustav.as_bytes(),
                Compression::Lz4,
            )],
            false,
        );
        assert_eq!(read_meta(&pak).unwrap().unwrap().folder, "GustavDev");
    }

    #[test]
    fn skips_deletion_entries() {
        let mut list = files(Compression::Lz4);
        list[1].deleted = true;
        assert_eq!(read_meta(&build(18, &list, false)).unwrap(), None);
    }

    #[test]
    fn folder_falls_back_to_the_directory() {
        let meta = META.replace(
            r#"<attribute id="Folder" type="LSString" value="Waypoint" />"#,
            "",
        );
        let pak = build(
            18,
            &[TestFile::new(
                "Mods/Dir/meta.lsx",
                meta.as_bytes(),
                Compression::Zlib,
            )],
            false,
        );
        assert_eq!(read_meta(&pak).unwrap().unwrap().folder, "Dir");
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        assert_eq!(
            read_meta(b"PK\x03\x04 zip file").unwrap_err(),
            Error::NotAPak
        );
        let mut pak = build(18, &files(Compression::Lz4), false);
        assert!(matches!(
            read_meta(&pak[..20]),
            Err(Error::Truncated { .. })
        ));
        assert!(matches!(
            read_meta(&pak[..pak.len() - 1]),
            Err(Error::Truncated { .. })
        ));

        pak[4] = 13;
        assert_eq!(read_meta(&pak).unwrap_err(), Error::UnsupportedVersion(13));

        let mut list = files(Compression::Lz4);
        list[1].flags_override = Some(0x24);
        assert_eq!(
            read_meta(&build(18, &list, false)).unwrap_err(),
            Error::UnsupportedCompression(4)
        );

        // A meta.lsx whose stored size disagrees with its LZ4 block.
        let mut list = files(Compression::Lz4);
        list[1].uncompressed_override = Some(10);
        assert!(matches!(
            read_meta(&build(18, &list, false)),
            Err(Error::Corrupt(_))
        ));

        // A file list claiming more entries than its block can hold.
        let pak = build(18, &files(Compression::Lz4), false);
        let header = parse_header(&pak).unwrap();
        let mut list_bytes = pak[header.file_list_offset as usize..].to_vec();
        list_bytes[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(
            parse_file_list(&header, &list_bytes),
            Err(Error::Corrupt(_))
        ));
    }

    #[test]
    fn parses_header_fields() {
        let pak = build(16, &files(Compression::None), false);
        let h = parse_header(&pak[..HEADER_LEN]).unwrap();
        assert_eq!(
            (h.version, h.num_parts, h.is_solid(), h.data_offset()),
            (16, 1, false, 40)
        );
        assert_eq!(
            h.file_list_offset + u64::from(h.file_list_size),
            pak.len() as u64
        );
        let entries = parse_file_list(&h, &pak[h.file_list_offset as usize..]).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[1].path, META_PATH);
        assert_eq!(entries[1].compression().unwrap(), Compression::None);
        // v15's header is two bytes shorter: no part count.
        let pak = build(15, &files(Compression::None), false);
        let h = parse_header(&pak[..38]).unwrap();
        assert_eq!((h.num_parts, h.data_offset()), (1, 38));
    }
}
