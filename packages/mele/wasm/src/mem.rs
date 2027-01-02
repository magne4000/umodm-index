//! `.mem`: textures for Mass Effect Modder, which writes them into the game's packages.
//! umodm makes of each what LE Texture Override puts in the place of the game's as it
//! runs: texture files (`.tfc`), which hold the large images as the game reads them, and
//! a list of them, from which the `merge` transform makes the loader's own file.
//!
//! The format, and what Mass Effect Modder does of each texture, are in its sources:
//! `Misc/MiscMods.cpp` and `MipMaps/MipMapsReplace.cpp` of
//! <https://github.com/MassEffectModder/MassEffectModder>.

use std::collections::HashMap;
use std::io::Read as _;

use serde::{Deserialize, Serialize};

use crate::merge::known::{self, Row};
use crate::merge::oodle::{BLOCK, compress};
use crate::merge::package::{Game, Reader, put};
use crate::merge::textures::FORMATS;

/// `TMOD`, which a `.mem` starts with.
const TAG: u32 = 0x444F_4D54;
/// The version of those for the Legendary Edition.
const VERSION: u32 = 3;
/// The kind of a texture: `FDDS`.
const TEXTURE: u32 = 0x5344_4446;
/// The flag of one whose pixel format takes the place of the game's.
const CONVERT: u32 = 2;
/// What starts a packed image of a texture file.
const CHUNK: u32 = 0x9E2A_83C1;
/// What a texture file holds at most, before it is packed: the game counts places in
/// one up to 2 GB.
const FILE: u64 = 0x7000_0000;
/// How many of its smallest images a texture that streams has at hand.
const AT_HAND: usize = 6;
/// The images the loader takes of a texture at most.
const IMAGES: usize = 13;
/// An image at hand this large is packed.
const PACKED: usize = 4096;

/// The folder umodm makes of a `.mem` has these, and its texture files, `0.tfc` and on.
pub const LIST: &str = "textures.json";
pub const IMAGES_AT_HAND: &str = "images.bin";

/// The textures of a `.mem`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct List {
    /// The game they are for: 1, 2 or 3.
    pub game: u8,
    /// The identifier of each texture file, in hexadecimal.
    pub files: Vec<String>,
    pub textures: Vec<Texture>,
    pub left: Vec<Left>,
}

/// A texture that takes the place of one of the game's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Texture {
    pub crc: u32,
    /// Its pixel format, by its place in [`FORMATS`].
    pub format: u8,
    /// The texture file with its large images.
    pub file: usize,
    /// Whether it is the game's own texture.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub same: bool,
    /// The largest first.
    pub images: Vec<Image>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Image {
    pub width: u16,
    pub height: u16,
    pub size: u32,
    /// How many bytes it has where it lies, packed when that is not its size.
    pub packed: u32,
    /// Where that is: in its texture file, or in [`IMAGES_AT_HAND`].
    pub place: u64,
    pub at_hand: bool,
}

/// A texture umodm does not install, and why.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Left {
    pub name: String,
    pub why: Why,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// It is a film, which the loader does not replace.
    Film,
    /// The game has no such texture.
    Unknown,
    /// Its pixels are stored otherwise than the game's, and it does not say that it
    /// should change that; or in no way the game reads.
    Format,
    /// It has another shape than the game's, or lacks the smaller images.
    Shape,
}

/// What `decode` needs to know of a part.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum About {
    /// The start of a texture file: its identifier.
    File {
        game: u8,
        guid: String,
    },
    Texture(Wanted),
    Left(Left),
}

/// What the game's texture is, of which another takes the place.
#[derive(Serialize, Deserialize)]
struct Wanted {
    crc: u32,
    name: String,
    format: u8,
    single: bool,
    width: u16,
    height: u16,
}

/// What `finish` needs to know of a part.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Told {
    File {
        game: u8,
        guid: String,
    },
    /// Where its images lie counts from its own start, or from that of the images at
    /// hand, as many bytes as it says after the JSON.
    Texture(Texture, usize),
    Left(Left),
}

/// What the archive's table gives.
pub enum Table {
    /// These ranges of it are needed.
    Need(Vec<(u64, u64)>),
    Files(Vec<File>),
}

/// A texture file to make: its name, and its parts.
pub struct File {
    pub path: String,
    pub parts: Vec<Part>,
}

pub struct Part {
    pub offset: u64,
    pub length: u64,
    pub size: u64,
    pub about: String,
}

/// A texture, as the table lists it.
struct Entry {
    kind: u32,
    name: String,
    offset: u64,
    size: u64,
}

pub fn game(number: u8) -> Option<Game> {
    match number {
        1 => Some(Game::Le1),
        2 => Some(Game::Le2),
        3 => Some(Game::Le3),
        _ => None,
    }
}

/// How Mass Effect Modder numbers an image: its CRC-32, each bit turned over.
pub fn number(bytes: &[u8]) -> u32 {
    const TABLES: [[u32; 256]; 8] = {
        let mut tables = [[0; 256]; 8];
        let mut i = 0;
        while i < 256 {
            let (mut sum, mut bit) = (i as u32, 0);
            while bit < 8 {
                sum = (sum >> 1) ^ (0xEDB8_8320 * (sum & 1));
                bit += 1;
            }
            tables[0][i] = sum;
            i += 1;
        }
        let mut t = 1;
        while t < 8 {
            let mut i = 0;
            while i < 256 {
                let before = tables[t - 1][i];
                tables[t][i] = (before >> 8) ^ tables[0][(before & 0xFF) as usize];
                i += 1;
            }
            t += 1;
        }
        tables
    };
    let (eights, rest) = bytes.as_chunks::<8>();
    let sum = eights.iter().fold(!0, |sum: u32, eight| {
        let value = u64::from_le_bytes(*eight) ^ u64::from(sum);
        let place = |i: usize| TABLES[7 - i][(value >> (8 * i) & 0xFF) as usize];
        (0..8).fold(0, |sum, i| sum ^ place(i))
    });
    let next = |sum: u32, byte: &u8| TABLES[0][(sum as u8 ^ byte) as usize] ^ (sum >> 8);
    rest.iter().fold(sum, next)
}

/// Reads the table of a `.mem` of `size` bytes. `chunks`: the ranges read so far, each
/// from its offset.
pub fn read_table(size: u64, chunks: &[(u64, &[u8])]) -> Result<Table, String> {
    let Some((_, head)) = chunks.first() else {
        return Ok(Table::Need(vec![(0, size.min(16))]));
    };
    let mut r = Reader::new(head, 0);
    if r.u32()? != TAG {
        return Err("it is not a texture package of Mass Effect Modder".into());
    }
    if r.u32()? != VERSION {
        return Err("the textures are for the original games, not the Legendary Edition".into());
    }
    let at = r.u64()?;
    let Some((_, table)) = chunks.get(1) else {
        let length = size.checked_sub(at).ok_or("it is damaged")?;
        return Ok(Table::Need(vec![(at, length)]));
    };
    let mut r = Reader::new(table, 0);
    let number = u8::try_from(r.u32()?).unwrap_or(0);
    let for_game = game(number).ok_or("it is for an unknown game")?;
    let mut entries = Vec::new();
    for _ in 0..r.count()? {
        let kind = r.u32()?;
        let name = table[r.at..].iter().take_while(|byte| **byte != 0).count();
        let name = String::from_utf8_lossy(r.take(name)?).into_owned();
        r.take(1)?;
        let (offset, size) = (r.u64()?, r.u64()?);
        r.take(8)?;
        entries.push(Entry {
            kind,
            name,
            offset,
            size,
        });
    }
    // Each starts with its flags, its number, and how long it is.
    let heads = &chunks[2..];
    if heads.len() < entries.len() {
        let spans = entries.iter().map(|entry| (entry.offset, 20)).collect();
        return Ok(Table::Need(spans));
    }
    let id = md5::Context::new();
    let id = heads.iter().fold(id, |mut id, (_, head)| {
        id.consume(head);
        id
    });
    files(number, for_game, &entries, heads, id)
}

/// The texture files to make of `entries`, each with its `heads`. `id` tells the `.mem`
/// from any other.
fn files(
    number: u8,
    for_game: Game,
    entries: &[Entry],
    heads: &[(u64, &[u8])],
    id: md5::Context,
) -> Result<Table, String> {
    let rows = known::table(for_game);
    let mut by_number: HashMap<u32, &Row> = HashMap::new();
    for row in &rows {
        by_number.entry(row.crc).or_insert(row);
    }
    let crc = |at: usize| Reader::new(heads[at].1, 4).u32();
    // Of two with one number, the last is the one installed.
    let mut last = HashMap::new();
    for at in 0..entries.len() {
        last.insert(crc(at)?, at);
    }

    let mut files: Vec<File> = Vec::new();
    let mut held = 0;
    for (at, entry) in entries.iter().enumerate() {
        let crc = crc(at)?;
        if last[&crc] != at || is_blank(crc) {
            continue;
        }
        let size = u64::from(Reader::new(heads[at].1, 12).u32()?);
        let row = by_number.get(&crc);
        let name = match (&*entry.name, row) {
            ("", Some(row)) => row.name().to_owned(),
            ("", None) => format!("0x{crc:08X}"),
            (name, _) => name.to_owned(),
        };
        let why = match row {
            _ if entry.kind != TEXTURE => Some(Why::Film),
            None => Some(Why::Unknown),
            _ => None,
        };
        let about = match (why, row) {
            (None, Some(row)) => About::Texture(Wanted {
                crc,
                name,
                format: row.format,
                single: row.single,
                width: row.width,
                height: row.height,
            }),
            (why, _) => About::Left(Left {
                name,
                why: why.unwrap_or(Why::Unknown),
            }),
        };
        let part = match about {
            // It takes nothing of the archive.
            About::Left(_) => (0, 0, 0),
            _ => (entry.offset, entry.size + 8, size),
        };
        held += part.2;
        if files.is_empty() || held > FILE {
            held = part.2;
            let mut id = id.clone();
            id.consume([files.len() as u8]);
            files.push(File {
                path: format!("{}.tfc", files.len()),
                parts: vec![Part {
                    offset: 0,
                    length: 0,
                    size: 16,
                    about: json(&About::File {
                        game: number,
                        guid: format!("{:x}", id.finalize()),
                    })?,
                }],
            });
        }
        let file = files.last_mut().expect("one was just added");
        file.parts.push(Part {
            offset: part.0,
            length: part.1,
            size: part.2,
            about: json(&about)?,
        });
    }
    if files.is_empty() {
        return Err("it has no textures".into());
    }
    Ok(Table::Files(files))
}

fn json(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

/// Whether the image with the number `crc` has one colour, or none: many textures of the
/// game share it, and Mass Effect Modder leaves them (`TreeScan::IsBlankTexture`).
fn is_blank(crc: u32) -> bool {
    const BLANK: [u32; 42] = [
        0x0A5F_0BEA,
        0x0E17_4561,
        0x104A_50D1,
        0x1DF1_15DD,
        0x22BC_D339,
        0x270B_666B,
        0x2868_7114,
        0x3501_3CC0,
        0x38E3_FFEE,
        0x3D57_0562,
        0x450B_9A51,
        0x4994_D034,
        0x4D14_CF12,
        0x4D55_8A87,
        0x53D3_A11E,
        0x54AB_2D79,
        0x58C7_15E3,
        0x5B83_5EB5,
        0x64CD_1504,
        0x7276_7881,
        0x7400_F70D,
        0x75DA_7513,
        0x7745_2EB8,
        0x7BAC_27D6,
        0x8117_3232,
        0x868D_B039,
        0x8A72_9CC9,
        0x8A99_F553,
        0x9141_2D11,
        0x93E3_1E81,
        0x9819_367B,
        0xA6BA_FBBA,
        0xB42D_608E,
        0xC7C0_EFB3,
        0xDB8E_C88D,
        0xE52D_43BA,
        0xE6F5_AA52,
        0xE92E_CBF8,
        0xEEB8_BF95,
        0xF269_7AA7,
        0xFE04_D332,
        0xFEE0_0359,
    ];
    BLANK.binary_search(&crc).is_ok()
}

/// Makes the part that `about` tells of, from its `stored` bytes: those of the texture
/// file, and what [`finish`] is told.
pub fn decode(about: &str, stored: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let about: About = serde_json::from_str(about).map_err(|error| error.to_string())?;
    let wanted = match about {
        About::File { game, guid } => {
            let bytes = guid_bytes(&guid)?;
            return Ok((bytes, tell(&Told::File { game, guid }, &[])?));
        }
        About::Left(left) => return Ok((Vec::new(), tell(&Told::Left(left), &[])?)),
        About::Texture(wanted) => wanted,
    };
    let damaged = |error: String| format!("{} is damaged: {error}", wanted.name);
    let flags = Reader::new(stored, 0).u32().map_err(damaged)?;
    let dds = unpack(stored.get(8..).unwrap_or_default()).map_err(damaged)?;
    let images = match images(&dds, &wanted, flags & CONVERT != 0).map_err(damaged)? {
        Ok(images) => images,
        Err(why) => {
            let name = wanted.name;
            return Ok((Vec::new(), tell(&Told::Left(Left { name, why }), &[])?));
        }
    };
    let (format, images) = images;
    let same = images
        .first()
        .is_some_and(|(_, _, top)| number(top) == wanted.crc);

    let (mut file, mut at_hand) = (Vec::new(), Vec::new());
    let count = images.len();
    // One with a byte for each pixel never streams.
    let whole = wanted.single || FORMATS[usize::from(format)] == "PF_G8";
    let images = images
        .into_iter()
        .enumerate()
        .map(|(at, (width, height, bytes))| {
            let size = bytes.len() as u32;
            let is_at_hand = whole || count - at <= AT_HAND;
            let into = if is_at_hand { &mut at_hand } else { &mut file };
            let place = into.len();
            match is_at_hand {
                true if bytes.len() < PACKED => into.extend(bytes),
                true => into.extend(bytes.chunks(BLOCK).flat_map(compress)),
                false => chunk(bytes, into),
            }
            // One that would not get smaller stays as it is.
            if is_at_hand && into.len() - place >= bytes.len() {
                into.truncate(place);
                into.extend(bytes);
            }
            Image {
                width,
                height,
                size,
                packed: (into.len() - place) as u32,
                place: place as u64,
                at_hand: is_at_hand,
            }
        });
    let texture = Texture {
        crc: wanted.crc,
        format,
        file: 0,
        same,
        images: images.collect(),
    };
    let told = tell(&Told::Texture(texture, at_hand.len()), &at_hand)?;
    Ok((file, told))
}

/// The bytes of an identifier of [`List::files`].
pub fn guid_bytes(guid: &str) -> Result<Vec<u8>, String> {
    let digits = guid.as_bytes().chunks(2);
    let bytes = digits.map(|two| {
        let two = std::str::from_utf8(two).map_err(|error| error.to_string())?;
        u8::from_str_radix(two, 16).map_err(|error| error.to_string())
    });
    bytes.collect()
}

/// JSON, a zero, and `bytes`.
fn tell(told: &Told, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = json(told)?.into_bytes();
    out.push(0);
    out.extend(bytes);
    Ok(out)
}

/// The bytes `packed` holds, in blocks of 256 KB, each packed alone.
fn unpack(packed: &[u8]) -> Result<Vec<u8>, String> {
    let mut r = Reader::new(packed, 0);
    let (_, size, how) = (r.u32()?, r.u32()? as usize, r.u32()?);
    let block = match how & !0xFFFF {
        0 => BLOCK,
        block => block as usize,
    };
    let blocks = (0..size.div_ceil(block)).map(|_| Ok((r.count()?, r.count()?)));
    let blocks = blocks.collect::<Result<Vec<_>, String>>()?;
    let mut out = Vec::with_capacity(size);
    for (length, size) in blocks {
        let bytes = r.take(length)?;
        let from = out.len();
        match how & 0xFFFF {
            2 => {
                let plain = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(bytes, size);
                out.extend(plain.map_err(|error| error.to_string())?);
            }
            3 => {
                let (head, stream) = bytes.split_at_checked(5).ok_or("unexpected end of file")?;
                let dictionary = Reader::new(head, 1).u32()?;
                lzma_rust2::LzmaReader::new_with_props(
                    stream,
                    size as u64,
                    head[0],
                    dictionary,
                    None,
                )
                .and_then(|mut reader| reader.read_to_end(&mut out))
                .map_err(|error| error.to_string())?;
            }
            other => return Err(format!("it is packed in an unknown way ({other})")),
        }
        if out.len() - from != size {
            return Err(format!(
                "a block holds {} bytes, not {size}",
                out.len() - from
            ));
        }
    }
    match out.len() == size {
        true => Ok(out),
        false => Err(format!("it holds {} bytes, not {size}", out.len())),
    }
}

/// The images to install of a texture, the largest first: the size and the bytes of each.
type Images<'a> = (u8, Vec<(u16, u16, &'a [u8])>);

/// The pixel format and the images of `dds` that take the place of the `wanted` texture's,
/// as Mass Effect Modder takes them, or why none does. `converts`: whether the texture may
/// change the format of the game's.
fn images<'a>(
    dds: &'a [u8],
    wanted: &Wanted,
    converts: bool,
) -> Result<Result<Images<'a>, Why>, String> {
    let mut r = Reader::new(dds, 0);
    if r.take(4)? != b"DDS " || r.u32()? != 124 {
        return Err("it is not a DDS image".into());
    }
    r.take(4)?;
    let (height, width) = (r.u32()?, r.u32()?);
    r.take(8)?;
    let count = r.u32()?.max(1) as usize;
    r.at = 84;
    let code = r.array::<4>()?;
    let (bits, red, green, blue) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
    r.at = 128;
    let format = match (&code, bits, red, green, blue) {
        (b"DXT1", ..) => "PF_DXT1",
        (b"DXT3", ..) => "PF_DXT3",
        (b"DXT5", ..) => "PF_DXT5",
        (b"ATI2", ..) => "PF_NormalMap_HQ",
        (b"DX10", ..) => {
            let format = r.u32()?;
            r.take(16)?;
            match format {
                11 => "PF_A16B16G16R16_UNORM",
                24 => "PF_A2B10G10R10",
                61 => "PF_G8",
                71 => "PF_DXT1",
                74 => "PF_DXT3",
                77 => "PF_DXT5",
                83 => "PF_BC5",
                98 => "PF_BC7",
                _ => return Ok(Err(Why::Format)),
            }
        }
        ([21, 0, 0, 0], ..) | ([0, 0, 0, 0], 32, 0xFF_0000, 0xFF00, 0xFF) => "PF_A8R8G8B8",
        ([60, 0, 0, 0], ..) | ([0, 0, 0, 0], 16, 0xFF, 0xFF00, 0) => "PF_V8U8",
        ([50, 0, 0, 0], ..) | ([0, 0, 0, 0], 8, 0xFF, 0, 0) => "PF_G8",
        _ => return Ok(Err(Why::Format)),
    };
    let at = FORMATS.iter().position(|known| *known == format);
    let at = at.expect("each is a format of the game") as u8;
    if at != wanted.format && !converts {
        return Ok(Err(Why::Format));
    }
    let (width, height) = (width as usize, height as usize);
    let (wide, high) = (usize::from(wanted.width), usize::from(wanted.height));
    let is_whole = |side: usize| side.is_power_of_two() && side <= 1 << 14;
    if !is_whole(width) || !is_whole(height) || width * high != height * wide {
        return Ok(Err(Why::Shape));
    }
    // How many bytes a pixel has, or a square of 4 by 4.
    let (squares, bytes) = match format {
        "PF_DXT1" => (true, 8),
        "PF_DXT3" | "PF_DXT5" | "PF_NormalMap_HQ" | "PF_BC5" | "PF_BC7" => (true, 16),
        "PF_A16B16G16R16_UNORM" => (false, 8),
        "PF_G8" => (false, 1),
        "PF_V8U8" => (false, 2),
        _ => (false, 4),
    };
    let mut images = Vec::new();
    for i in 0..count {
        let (width, height) = ((width >> i).max(1), (height >> i).max(1));
        let pixels = match squares {
            true => width.div_ceil(4) * height.div_ceil(4),
            false => width * height,
        };
        let image = r.take(pixels * bytes)?;
        // The game has no smaller squares.
        if !(squares && width < 4 && height < 4) {
            // The game gives an image of less than a square the size of one.
            let least = if squares { 4 } else { 1 };
            let size = |side: usize| side.max(least) as u16;
            images.push((size(width), size(height), image));
        }
    }
    if wanted.single {
        images.truncate(1);
    }
    let lacks = images.is_empty() || images.len() == 1 && !wanted.single && width.max(height) > 4;
    if lacks || images.len() > IMAGES {
        return Ok(Err(Why::Shape));
    }
    Ok(Ok((at, images)))
}

/// Packs an image as the game reads it in a texture file.
fn chunk(bytes: &[u8], out: &mut Vec<u8>) {
    let start = out.len();
    let count = bytes.len().div_ceil(BLOCK);
    let data = start + 16 + 8 * count;
    out.resize(data, 0);
    let mut sizes = Vec::with_capacity(8 * count);
    for block in bytes.chunks(BLOCK) {
        let packed = compress(block);
        put(&mut sizes, packed.len() as i32);
        put(&mut sizes, block.len() as i32);
        out.extend(packed);
    }
    let mut head = CHUNK.to_le_bytes().to_vec();
    put(&mut head, BLOCK as i32);
    put(&mut head, (out.len() - data) as i32);
    put(&mut head, bytes.len() as i32);
    head.extend(sizes);
    out[start..data].copy_from_slice(&head);
}

/// The list of the textures, and the images at hand, once the parts of every texture file
/// are written: how long each is there, and what [`decode`] told of it.
pub fn finish(parts: &[Vec<(u64, Vec<u8>)>]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let (mut list, mut images) = (List::default(), Vec::new());
    for (file, parts) in parts.iter().enumerate() {
        let mut place = 0;
        for (length, told) in parts {
            let end = told.iter().position(|byte| *byte == 0).ok_or("no end")?;
            let (json, own) = (&told[..end], &told[end + 1..]);
            let told = serde_json::from_slice(json).map_err(|error| error.to_string())?;
            match told {
                Told::File { game, guid } => {
                    list.game = game;
                    list.files.push(guid);
                }
                Told::Left(left) => list.left.push(left),
                Told::Texture(mut texture, size) => {
                    texture.file = file;
                    for image in &mut texture.images {
                        image.place += if image.at_hand {
                            images.len() as u64
                        } else {
                            place
                        };
                    }
                    images.extend(own.get(..size).ok_or("unexpected end of file")?);
                    list.textures.push(texture);
                }
            }
            place += length;
        }
    }
    let list = serde_json::to_vec(&list).map_err(|error| error.to_string())?;
    Ok(vec![
        (LIST.to_owned(), list),
        (IMAGES_AT_HAND.to_owned(), images),
    ])
}

#[cfg(test)]
pub mod tests {
    use std::io::Write as _;

    use super::*;
    use crate::merge::oodle::Decoder;

    /// A DDS image of `width` by `height` in DXT1, and its smaller ones, each square of an
    /// image the number of that image.
    pub fn dxt1(width: u32, height: u32) -> Vec<u8> {
        let count = width.max(height).ilog2() + 1;
        let mut out = b"DDS ".to_vec();
        for part in [124, 0xA_1007, height, width, 0, 0, count] {
            put(&mut out, part as i32);
        }
        out.resize(84, 0);
        out.extend(b"DXT1");
        out.resize(128, 0);
        for i in 0..count {
            let side = |side: u32| (side >> i).max(1).div_ceil(4) as usize;
            out.resize(out.len() + side(width) * side(height) * 8, i as u8);
        }
        out
    }

    fn lzma(bytes: &[u8]) -> Vec<u8> {
        let options = lzma_rust2::LzmaOptions::with_preset(1);
        let writer = lzma_rust2::LzmaWriter::new_no_header(Vec::new(), &options, false);
        let mut writer = writer.unwrap();
        writer.write_all(bytes).unwrap();
        let mut out = vec![options.get_props()];
        out.extend(options.dict_size.to_le_bytes());
        out.extend(writer.finish().unwrap());
        out
    }

    /// A `.mem` for `game` of `textures`: the kind, the name, the flags, the number and the
    /// image of each. Every second one is packed with zlib.
    pub fn mem(game: u32, textures: &[(u32, &str, u32, u32, Vec<u8>)]) -> Vec<u8> {
        let mut out = b"TMOD\x03\0\0\0".to_vec();
        out.resize(16, 0);
        let mut table = game.to_le_bytes().to_vec();
        put(&mut table, textures.len() as i32);
        for (at, (kind, name, flags, crc, image)) in textures.iter().enumerate() {
            let blocks = image.chunks(BLOCK).map(|block| match at % 2 {
                0 => (lzma(block), block.len()),
                _ => (
                    miniz_oxide::deflate::compress_to_vec_zlib(block, 6),
                    block.len(),
                ),
            });
            let blocks: Vec<_> = blocks.collect();
            let packed: usize = blocks.iter().map(|(block, _)| block.len()).sum();
            let place = out.len() as u64;
            let how = BLOCK as u32 | if at % 2 == 0 { 3 } else { 2 };
            for part in [*flags, *crc, packed as u32, image.len() as u32, how] {
                out.extend(part.to_le_bytes());
            }
            for (block, size) in &blocks {
                put(&mut out, block.len() as i32);
                put(&mut out, *size as i32);
            }
            blocks.iter().for_each(|(block, _)| out.extend(block));
            table.extend(kind.to_le_bytes());
            table.extend(name.as_bytes());
            table.push(0);
            for part in [place, out.len() as u64 - place - 8, 0] {
                table.extend(part.to_le_bytes());
            }
        }
        let end = out.len() as u64;
        out[8..16].copy_from_slice(&end.to_le_bytes());
        out.extend(table);
        out
    }

    /// The files umodm makes of `bytes`.
    pub fn open(bytes: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
        let mut spans: Vec<(u64, u64)> = Vec::new();
        let part = |(at, length): (u64, u64)| &bytes[at as usize..(at + length) as usize];
        let files = loop {
            let chunks = spans.iter().map(|span| (span.0, part(*span)));
            match read_table(bytes.len() as u64, &chunks.collect::<Vec<_>>())? {
                Table::Need(more) => spans.extend(more),
                Table::Files(files) => break files,
            }
        };
        let (mut out, mut all) = (HashMap::new(), Vec::new());
        for file in files {
            let (mut whole, mut told) = (Vec::new(), Vec::new());
            for own in &file.parts {
                let (made, more) = decode(&own.about, part((own.offset, own.length)))?;
                told.push((made.len() as u64, more));
                whole.extend(made);
            }
            out.insert(file.path, whole);
            all.push(told);
        }
        out.extend(finish(&all)?);
        Ok(out)
    }

    /// A texture of the game that streams, in DXT1.
    pub fn streams(game: Game) -> Row {
        let rows = known::table(game).into_iter();
        let mut rows = rows.filter(|row| {
            FORMATS[usize::from(row.format)] == "PF_DXT1" && !row.single && row.width == row.height
        });
        rows.next().unwrap()
    }

    #[test]
    fn an_image_has_mass_effect_modders_number() {
        // The CRC-32 of these digits is 0xCBF43926.
        assert_eq!(number(b"123456789"), !0xCBF4_3926);
    }

    #[test]
    fn a_texture_becomes_what_the_game_reads() {
        let row = streams(Game::Le2);
        let film = 0x5349_4246;
        let images = [dxt1(1024, 1024), dxt1(64, 64), dxt1(2048, 2048)];
        let [first, other, last] = images.clone();
        let bytes = mem(
            2,
            &[
                (TEXTURE, "Old", 0, row.crc, first),
                (film, "Advert", 0, 5, b"BIKi".to_vec()),
                (TEXTURE, "", 1, 0xABCD, other),
                // The last of two with one number is the one installed.
                (TEXTURE, "New", 0, row.crc, last),
            ],
        );
        let files = open(&bytes).unwrap();
        let list: List = serde_json::from_slice(&files[LIST]).unwrap();
        assert_eq!((list.game, list.files.len()), (2, 1));
        let left = |name: &str, why| Left {
            name: name.into(),
            why,
        };
        assert_eq!(
            list.left,
            [left("Advert", Why::Film), left("0x0000ABCD", Why::Unknown)]
        );
        let [texture] = &list.textures[..] else {
            panic!("{:?}", list.textures);
        };
        assert!(!texture.same);

        // 2048 to 4, the six smallest at hand.
        let sizes: Vec<u16> = texture.images.iter().map(|image| image.width).collect();
        assert_eq!(sizes, [2048, 1024, 512, 256, 128, 64, 32, 16, 8, 4]);
        let at_hand = texture.images.iter().position(|image| image.at_hand);
        assert_eq!(at_hand, Some(4));
        let (file, images) = (&files["0.tfc"], &files[IMAGES_AT_HAND]);
        assert_eq!(file[..16], guid_bytes(&list.files[0]).unwrap());
        for (at, image) in texture.images.iter().enumerate() {
            let from = if image.at_hand { images } else { file };
            let packed = &from[image.place as usize..][..image.packed as usize];
            let mut plain = Vec::new();
            if image.at_hand {
                // 128 by 128 has 8 KB, which is packed.
                assert_eq!(image.packed < image.size, at == 4);
                plain = match at {
                    4 => Decoder::new().block(packed, image.size as usize).unwrap(),
                    _ => packed.to_vec(),
                };
            } else {
                let mut r = Reader::new(packed, 0);
                assert_eq!(r.u32(), Ok(CHUNK));
                assert_eq!(r.count(), Ok(BLOCK));
                let (_, size) = (r.count().unwrap(), r.count().unwrap());
                assert_eq!(size, image.size as usize);
                let blocks = (0..size.div_ceil(BLOCK)).map(|_| (r.count(), r.count()));
                for (packed, size) in blocks.collect::<Vec<_>>() {
                    let packed = r.take(packed.unwrap()).unwrap();
                    plain.extend(Decoder::new().block(packed, size.unwrap()).unwrap());
                }
            }
            assert!(plain.iter().all(|byte| *byte == at as u8), "{at}");
            assert_eq!(plain.len(), usize::from(image.width).pow(2) / 2);
        }
    }

    #[test]
    fn the_smallest_image_of_a_wide_texture_is_a_square() {
        let rows = known::table(Game::Le1).into_iter();
        let mut rows = rows.filter(|row| {
            let format = FORMATS[usize::from(row.format)];
            format == "PF_DXT1" && !row.single && row.width == 2 * row.height
        });
        let crc = rows.next().unwrap().crc;
        let files = open(&mem(1, &[(TEXTURE, "A", 0, crc, dxt1(64, 32))])).unwrap();
        let list: List = serde_json::from_slice(&files[LIST]).unwrap();
        let sizes = list.textures[0].images.iter();
        let sizes: Vec<_> = sizes.map(|own| (own.width, own.height)).collect();
        assert_eq!(sizes, [(64, 32), (32, 16), (16, 8), (8, 4), (4, 4)]);
    }

    #[test]
    fn what_does_not_fit_the_game_is_left_out() {
        let row = streams(Game::Le1);
        let why = |image: Vec<u8>, flags| {
            let files = open(&mem(1, &[(TEXTURE, "A", flags, row.crc, image)])).unwrap();
            let list: List = serde_json::from_slice(&files[LIST]).unwrap();
            assert_eq!(list.textures.len() + list.left.len(), 1);
            list.left.first().map(|left| left.why)
        };
        assert_eq!(why(dxt1(64, 64), 0), None);
        assert_eq!(why(dxt1(64, 32), 0), Some(Why::Shape));
        let mut alone = dxt1(64, 64);
        alone[28] = 1;
        assert_eq!(why(alone, 0), Some(Why::Shape));
        let mut other = dxt1(64, 64);
        other[84..88].copy_from_slice(b"DXT5");
        other.resize(128 + 5600, 0);
        assert_eq!(why(other.clone(), 0), Some(Why::Format));
        // It says that it changes the game's format.
        assert_eq!(why(other, 2), None);
    }

    #[test]
    fn what_is_no_texture_package_of_the_edition_is_refused() {
        let says = |bytes: &[u8]| open(bytes).unwrap_err();
        assert!(says(b"PK\x03\x04 and some more").contains("not a texture package"));
        let mut old = mem(1, &[]);
        old[4] = 2;
        assert!(says(&old).contains("original games"));
        assert!(says(&mem(1, &[])).contains("no textures"));
        assert!(says(&mem(7, &[])).contains("unknown game"));
        let mut cut = mem(
            1,
            &[(TEXTURE, "A", 0, streams(Game::Le1).crc, dxt1(64, 64))],
        );
        cut[16 + 8 + 20..][..40].fill(0xFF);
        assert!(says(&cut).starts_with("A is damaged"), "{}", says(&cut));
    }
}
