# bg3-pak: format notes and sources

Every fact below comes from a source read for this crate. Permalinks are
pinned to the commits read:

- LSLib (Norbyte/lslib) at `6f5f698`, as
  `LSLIB = https://github.com/Norbyte/lslib/blob/6f5f6987d10d8485876b8368431c948e4dea4f83`
- BG3ModManager (LaughingLeader/BG3ModManager) at `fc35358`, as
  `BG3MM = https://github.com/LaughingLeader/BG3ModManager/blob/fc3535868935c16b7260be0d5749c0d84b2a9b1a`
- Nexus Mods App, BG3 notes at `932d125`:
  https://github.com/Nexus-Mods/NexusMods.App/blob/932d125f14eef2883863483a1c427e37dd3f8899/docs/developers/games/0003-BaldursGate3.md
  (the same text as https://raw.githubusercontent.com/Nexus-Mods/NexusMods.App/main/docs/developers/games/0003-BaldursGate3.md)

"Unconfirmed" marks what no source settles.

## LSPK pak

### Versions

| Version | Game | Header | File entry |
|---|---|---|---|
| 15 | BG3 Early Access | `LSPKHeader15` | `FileEntry15` |
| 16 | BG3 EA Patch 4 | `LSPKHeader16` | `FileEntry15` |
| 18 | BG3 release | `LSPKHeader16` | `FileEntry18` |

Source: `LSLIB/LSLib/LS/Enums/PackageVersion.cs#L9-L11` (the game comments),
`LSLIB/LSLib/LS/PackageReader.cs#L257-L259` (the header/entry pairs). LSLib
reads no other BG3 version; 7, 9, 10 and 13 are Divinity: Original Sin 1/2
(same enum) and are refused here (`Error::UnsupportedVersion`). The Nexus
notes agree: "Version 18 is the latest version and the app supports v15 and
greater."

### Header

All integers little-endian. The signature `LSPK` (`0x4B50534C`,
`LSLIB/LSLib/LS/PackageFormat.cs#L8`) is at offset 0; v15+ read the header
struct at offset 4 (`PackageReader.cs#L254-L259`, `ReadHeaderAndFileList(view, 4)`).

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | `LSPK` |
| 4 | 4 | Version |
| 8 | 8 | FileListOffset |
| 16 | 4 | FileListSize |
| 20 | 1 | Flags (`0x02` AllowMemoryMapping, `0x04` Solid, `0x08` Preload) |
| 21 | 1 | Priority |
| 22 | 16 | Md5 |
| 38 | 2 | NumParts (v16, v18 only; v15 means 1 part) |

Source: `LSLIB/LSLib/LS/PackageFormat.cs#L164-L270` (`LSPKHeader15`,
`LSPKHeader16`, `PackageFlags`, all `Pack = 1`); `LSPKHeader15.ToCommonHeader`
sets `NumParts = 1`. The Nexus notes give the same table (38 bytes for v15,
40 for v16+). So `HEADER_LEN = 40` bytes from the start of a pak hold any
supported header.

### File list

At FileListOffset, FileListSize bytes: `u32 NumFiles`, `u32 CompressedSize`,
then one LZ4 **block** (no frame) of `NumFiles` fixed-size entries. FileListSize
includes the 8-byte prefix. The writer puts the list after all file data and
rewrites the header at offset 4 last.

Source: `LSLIB/LSLib/LS/PackageReader.cs#L99-L125` (`ReadCompressedFileList`:
the size prefix exists for `Version > 13`; decompression with
`CompressionFlags.MethodLZ4`, non-chunked → `LZ4Codec.Decode`, a raw block,
`LSLIB/LSLib/LS/Compression.cs#L99-L131`);
`LSLIB/LSLib/LS/PackageWriter.cs#L170-L198` (`WriteCompressedFileList`) and
`#L321-L360` (`PackageWriter_V15`, used for v15/16/18, `#L363-L371`).

`FileEntry15` (v15, v16), 296 bytes: `Name[256]` (NUL-terminated UTF-8),
`u64 OffsetInFile`, `u64 SizeOnDisk`, `u64 UncompressedSize`,
`u32 ArchivePart`, `u32 Flags`, `u32 Crc`, `u32 Unknown2`.

`FileEntry18` (v18), 272 bytes: `Name[256]`, `u32 OffsetInFile1`,
`u16 OffsetInFile2`, `u8 ArchivePart`, `u8 Flags`, `u32 SizeOnDisk`,
`u32 UncompressedSize`; offset = `OffsetInFile1 | OffsetInFile2 << 32`.

Source: `LSLIB/LSLib/LS/PackageFormat.cs#L379-L456`; name decoding with
`Utf8StringMarshaller` in `LSLIB/LSLib/LS/BinUtils.cs#L147-L158`. Same layouts
in the Nexus notes. Offsets are absolute in the archive part for v11+ (only
`ReadFileList`, used by ≤ v10, adds DataOffset: `PackageReader.cs#L131-L147`).
`FileEntry15.Flags` is a `u32` read into a byte-sized enum, so only its low
byte counts.

A file with `(OffsetInFile & 0x0000ffffffffffff) == 0xbeefdeadbeef` is a
deletion marker with no data (`LSLIB/LSLib/LS/PackageCommon.cs#L58-L61`); it is
skipped.

`ArchivePart` N > 0 means the bytes live in `<name>_N.pak`
(`Package.MakePartFilename`, `PackageReader.cs#L85-L91`; the writer starts a new part
past `MaxPackageSize`, `PackageWriter.cs#L100-L106`). `read_meta` returns
`Error::OtherPart(N)` for that case; the stepwise API reports the part in
`MetaLocation.archive_part` and `read_meta_from` passes it to `fetch`.

### Entry compression

`Flags & 0x0F`: 0 none, 1 zlib, 2 LZ4, 3 zstd; the high nibble is the level
(`0x10` fast, `0x20` default, `0x40` max) and does not affect decoding.
Source: `LSLIB/LSLib/LS/Enums/Compression.cs#L18-L41`.

| Method | Stored as | LSLib decoder (`Compression.cs`) | Here |
|---|---|---|---|
| none | raw; size is SizeOnDisk (`UncompressedSize` written as 0, `PackageFormat.cs` `FromCommon`; `PackageCommon.cs#L17`) | view stream, `#L159` | borrowed slice |
| zlib | zlib stream (RFC 1950) | `ZLibStream`, `#L162-L164` | `miniz_oxide::inflate::decompress_to_vec_zlib_with_limit` |
| LZ4 | raw LZ4 block of UncompressedSize bytes | `LZ4Codec.Decode`, must return exactly that size, `#L26-L38` | `lz4_flex::block::decompress_into`, same exact-size check |
| zstd | zstd frame | `ZstdSharp.DecompressionStream`, `#L134-L141` | `ruzstd::decoding::StreamingDecoder` |

A meta.lsx above `MAX_META_SIZE` (16 MiB) is refused before allocating: real
ones are a few KiB, and the cap keeps a corrupt size inside the sandbox's
2 GiB (this cap is this crate's choice, not a format rule). The file list
allocation is checked against the LZ4 block's maximum ratio (255:1) for the
same reason.

### Solid paks

With header flag `0x04`, every file is in one LZ4 **frame** that starts at
DataOffset (just after the header: 38 for v15, 40 for v16/18, LSLib sets
`DataOffset = offset + sizeof(header)` for v11+). Entry offsets start at
`DataOffset + 7` (after the 7-byte frame header) and follow each other in
list order; each file's bytes in the decompressed stream follow each other in
list order with UncompressedSize each.
Source: `LSLIB/LSLib/LS/PackageReader.cs#L161-L232` (`UnpackSolidSegment`).

Here the host fetches `[DataOffset, max(offset + SizeOnDisk))` (the whole
frame, as LSLib reads it) and the decoder streams through the files before
the meta.lsx to a sink, keeping only the meta.lsx's bytes. Unconfirmed: whether
any BG3 pak is solid at all: LSLib's writer never writes a solid frame (it
only skips padding for the flag, `PackageWriter.cs#L128-L131`), so the tests'
solid paks come from `lz4_flex`'s frame encoder, not from a Larian or LSLib
file.

### Which meta.lsx

A module's metadata is `Mods/<Folder>/meta.lsx`, matched case-insensitively
with exactly one directory level (BG3ModManager's
`^Mods/([^/]+)/meta.lsx` plus a file-name check,
`BG3MM/src/Core/Util/DivinityModDataLoader.cs#L448-L456`). A pak without one
is an override pak, which the game loads without a modsettings entry
(`#L566`, "Assume it's an override mod"; the Nexus notes: paks in the Mods
folder not listed in modsettings.lsx still override vanilla files).

A pak may hold several ("A pak may have multiple meta.lsx files for overriding
NumPlayers or something. Match against the pak name in that case",
`#L568-L586`): BG3ModManager takes the first, or one whose folder the pak's
file name contains. This crate first drops metas in Larian module folders
(the list below) when another remains, then applies BG3ModManager's rule
(`pak_name` in `read_meta_from`/`locate_meta`/`find_meta`), then takes the
first. Dropping Larian folders first is this crate's refinement, not
BG3ModManager's behaviour.

### Scripts for the Script Extender

A mod whose scripts Norbyte's Script Extender runs holds
`Mods/<Folder>/ScriptExtender/Config.json`, which names the version it requires
(https://github.com/Norbyte/bg3se/blob/main/Docs/API.md, "Create a file at
`Mods\YourMod\ScriptExtender\Config.json`"). The extender looks there and
nowhere else: `"Mods/" + dir + "/ScriptExtender/Config.json"`
(https://github.com/Norbyte/bg3se/blob/main/BG3Extender/Extender/Shared/ExtensionState.cpp).
The file list tells whether a pak has one, so nothing more is read.

## meta.lsx

LSX is XML: `<save><version .../><region id="Config"><node id="root"><children>`
with `<node id>` elements whose values are `<attribute id type value/>`
children and whose sub-nodes are under `<children>`. Source: LSLib's reader
`LSLIB/LSLib/LS/Resources/LSX/LSXReader.cs#L84-L276`, and the Nexus notes'
meta.lsx sample.

Read, as BG3ModManager does (`BG3MM/src/Core/Util/DivinityModDataLoader.cs#L168-L324`,
`ParseMetaFile`):

- the first `node id="ModuleInfo"`: `UUID`, `Folder`, `Name`, `MD5`,
  `PublishHandle`, version from `Version64` then `Version`
  (`VersionAttributes`, `#L32`). This crate reads the node's own attributes;
  BG3ModManager takes the first matching descendant, which can reach into
  `PublishVersion` when ModuleInfo has no version (a difference only for such
  malformed files).
- the first `node id="Dependencies"` anywhere, and its `ModuleShortDesc`
  descendants with a non-empty `UUID` (`#L251-L276`): `UUID`, `Folder`,
  `Name`, version.
- the Nexus notes list the same fields as what modsettings.lsx needs (Name,
  Folder, UUID, Version64, MD5) and Dependencies for health checks.

Lenient values: some meta.lsx files hold raw `&`, `<`, `>` in attribute
values, which BG3ModManager survives by escaping every `value="(.*?)"` before
parsing and unescaping Name/Description/Author after (`EscapeXmlAttributes`,
`#L127-L152`; `UnescapeXml`, `#L154-L166`). This crate's reader takes a value
up to its closing quote and decodes standard entities, keeping a bare `&`.
No XML crate is used: strict parsers reject those files.

Version packing (`LSLIB/LSLib/LS/Resource.cs#L14-L50`, `PackedVersion`):
64-bit = major:7 @55 | minor:8 @47 | revision:16 @31 | build:31; 32-bit =
major:4 @28 | minor:4 @24 | revision:8 @16 | build:16. A meta with only the
32-bit `Version` is repacked into Version64 that way. Unconfirmed: BG3ModManager
instead reads a lone `Version` value as if it were already 64-bit
(`DivinityModVersion2.FromInt`, `BG3MM/src/Core/Models/DivinityModVersion2.cs#L31`);
no source says what the game itself writes to modsettings.lsx for such a mod.

Larian's own modules (`LARIAN_MODULES`, `is_larian_module`): the UUID/Folder
pairs of `BG3MM/src/GUI/Resources/IgnoredMods.json` (Gustav, GustavDev,
GustavX, Shared, SharedDev, Engine, DiceSet_01..07, Honour, HonourX,
ModBrowser, MainUI, CrossplayUI, PhotoMode; the file's "Game" entry has no
UUID and is left out). The Nexus notes ask for such an exclusion list when
checking dependencies.

## modsettings.lsx

Path `%LOCALAPPDATA%\Larian Studios\Baldur's Gate 3\PlayerProfiles\Public\modsettings.lsx`
(Nexus notes).

### Patch 7 and later

```xml
<?xml version="1.0" encoding="UTF-8"?>
<save>
    <version major="4" minor="7" revision="1" build="200"/>
    <region id="ModuleSettings">
        <node id="root">
            <children>
                <node id="Mods">
                    <children>
                        <node id="ModuleShortDesc">
                            <attribute id="Folder" type="LSString" value="GustavDev"/>
                            <attribute id="MD5" type="LSString" value=""/>
                            <attribute id="Name" type="LSString" value="GustavDev"/>
                            <attribute id="PublishHandle" type="uint64" value="0"/>
                            <attribute id="UUID" type="guid" value="28ac9ce2-2aba-8cda-b3b5-6e922f71b6b8"/>
                            <attribute id="Version64" type="int64" value="36028797018963968"/>
                        </node>
                        <!-- one ModuleShortDesc per mod, in load order, last wins -->
```

Source: the Nexus notes ("The format of modsettings.lsx as of Patch 7"; the
first entry "Always included entry, represents the game files"; "last loaded
wins"); BG3ModManager's Patch 7 commit
https://github.com/LaughingLeader/BG3ModManager/commit/cd6a840d834e89de4981cfc148ccaabeb08619bb
("modsettings.lsx changes: UUID is a guid type now; A new PublishHandle
attribute is exported; ModOrder is removed; The top header version changed")
and its current template `BG3MM/src/Core/DivinityApp.cs#L33-L34`.

**ModOrder is not needed since Patch 7**: the game reads `Mods` alone, in
order. The renderer drops a `ModOrder` node from a Patch 7+ prior file. Before
Patch 7 (BG3ModManager's old template, header `4.0.9.331`, in the diff of
`cd6a840`), the file had `ModOrder` (`<node id="Module"><attribute id="UUID"
type="FixedString"/>` per mod, base module included, before `Mods`) and `Mods`
entries without PublishHandle and with `UUID` typed FixedString. The renderer
writes that layout only when the prior file's header is below 4.7 (Patch 7's
4.7.1.x per both sources), i.e. a game that has not been updated.

### Base module

The first `Mods` entry is the campaign module: GustavDev
(`28ac9ce2-2aba-8cda-b3b5-6e922f71b6b8`) up to Patch 7, GustavX
(`cb555efe-2d9e-131f-8195-a89329d218ea`) since Patch 8
(`BG3MM/src/Core/DivinityApp.cs#L44-L47`; commit "Use the new GustavX mod when
exporting", 2025-04-15,
https://github.com/LaughingLeader/BG3ModManager/commit/a3817725c92defef048af65f0522e8c61ff6a537;
export falls back GustavX → GustavDev,
`BG3MM/src/GUI/ViewModels/MainWindowViewModel.cs#L2904-L2930`;
`BuildOutputList` puts the adventure module first, `DivinityModDataLoader.cs#L1431-L1469`).

The renderer keeps the prior file's base entry verbatim (whichever of the two
it is, every attribute as the game wrote it) and only falls back, when the
prior has none or there is no prior, to `BaseModule::GustavX` (default) or
`GustavDev`. Fallback Version64 values: GustavX `145241946983074840` from
`BG3MM/src/GUI/Resources/IgnoredMods.json#L40-L48`; GustavDev
`36028797018963968` from the Nexus Patch 7 sample. Unconfirmed: whether the
game checks the base entry's Version64 against the installed game; keeping the
game's own entry avoids the question whenever a prior file exists.

### Header

The renderer keeps the prior `<version>` element with all its attributes
(and any other node of the file). A fresh file uses `4.8.0.100`, BG3ModManager's
template since "Update modsettings.lsx version for hotfix 30" (2025-05-07,
https://github.com/LaughingLeader/BG3ModManager/commit/c7a8419742fa324b7f82823352aae1fd666d0ca7).
The Nexus Patch 7 sample shows `4.7.1.200`; BG3ModManager's Patch 7 template
was `4.7.1.3`.

### Mod entries

Attributes, in the game's order: `Folder` LSString, `MD5` LSString (empty when
unknown: "MD5 doesn't seem to actually be used",
`DivinityModDataLoader.cs#L1481`; "MD5 can often be empty, use UUID as
identifier", Nexus notes), `Name` LSString, `PublishHandle` uint64 (0 when
absent), `UUID` guid, `Version64` int64 (0 when the meta has none, as
BG3ModManager's `VersionInt` of an empty version). Values are XML-escaped
(BG3ModManager escapes Name with `SecurityElement.Escape`, `#L1480`).

Unconfirmed: the game's own whitespace and line endings; the renderer writes
`\n` and four-space indentation like the Nexus sample, which BG3ModManager's
two-space output (`ExportModSettingsToFileAsync`, `#L1331-L1360`) shows the
game does not depend on.

## Dependencies of this crate

All pure Rust, no C toolchain, no `std::fs`/`std::time`; licences compatible
with the index's MIT OR Apache-2.0:

| Crate | Licence | Use |
|---|---|---|
| lz4_flex 0.14 | MIT | LZ4 block and frame |
| miniz_oxide 0.9 | MIT OR Zlib OR Apache-2.0 | zlib |
| ruzstd 0.9 | MIT | zstd (its encoder only in tests) |
| serde 1 (optional `serde` feature) | MIT OR Apache-2.0 | derives on public types |
