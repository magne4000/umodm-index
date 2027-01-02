//! `.m3to`: textures of a mod that LE Texture Override puts in the place of
//! the game's, out of the one `CombinedTextureOverrides.btp` it reads in a
//! DLC's folder.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Deserialize;

use super::package::{Game, Package, Reader, put};
use super::props::{self, Tag};
use super::types::Types;

#[derive(Deserialize)]
struct Manifest {
    game: String,
    #[serde(default)]
    textures: Vec<Texture>,
}

#[derive(Clone, Deserialize)]
struct Texture {
    #[serde(rename = "sourcepackage")]
    from: String,
    #[serde(rename = "textureifp")]
    path: String,
}

/// The packages a manifest takes its textures from.
pub fn packages(text: &str) -> Result<Vec<String>, String> {
    let manifest = read(text)?;
    let mut names: Vec<String> = manifest
        .textures
        .into_iter()
        .map(|texture| texture.from)
        .collect();
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

fn read(text: &str) -> Result<Manifest, String> {
    serde_json::from_str(&super::tables::strict(text))
        .map_err(|error| format!("it is invalid JSON: {error}"))
}

/// The number a pixel format goes by.
pub const FORMATS: [&str; 54] = [
    "PF_Unknown",
    "PF_A32B32G32R32F",
    "PF_A8R8G8B8",
    "PF_G8",
    "PF_G16",
    "PF_DXT1",
    "PF_DXT3",
    "PF_DXT5",
    "PF_UYVY",
    "PF_FloatRGB",
    "PF_FloatRGBA",
    "PF_DepthStencil",
    "PF_ShadowDepth",
    "PF_FilteredShadowDepth",
    "PF_R32F",
    "PF_G16R16",
    "PF_G16R16F",
    "PF_G16R16F_FILTER",
    "PF_G32R32F",
    "PF_A2B10G10R10",
    "PF_A16B16G16R16_UNORM",
    "PF_D24",
    "PF_R16F",
    "PF_R16F_FILTER",
    "PF_BC5",
    "PF_V8U8",
    "PF_A1",
    "PF_NormalMap_LQ",
    "PF_NormalMap_HQ",
    "PF_A16B16G16R16_FLOAT",
    "PF_A16B16G16R16_SNORM",
    "PF_FloatR11G11B10",
    "PF_A4R4G4B4",
    "PF_R5G6B5",
    "PF_G8R8",
    "PF_R8_UNORM",
    "PF_R8_UINT",
    "PF_R8_SINT",
    "PF_R16_FLOAT",
    "PF_R16_UNORM",
    "PF_R16_UINT",
    "PF_R16_SINT",
    "PF_R8G8_UNORM",
    "PF_R8G8_UINT",
    "PF_R8G8_SINT",
    "PF_R16G16_FLOAT",
    "PF_R16G16_UNORM",
    "PF_R16G16_UINT",
    "PF_R16G16_SINT",
    "PF_R32_FLOAT",
    "PF_R32_UINT",
    "PF_R32_SINT",
    "PF_A8",
    "PF_BC7",
];

/// What the file starts with, before its first texture.
pub const HEAD: usize = 48;
/// The bytes of a texture's entry, 13 places for mips included.
pub const ENTRY: usize = 836;
const MIPS: usize = 13;
/// A mip that lies in a texture file of the game's or the mod's.
pub const EXTERNAL: i32 = 4;
/// A mip in the loader's own file, which the loader unpacks.
pub const PACKED: i32 = 8;

/// A texture of the loader's file.
pub struct Listed {
    pub path: String,
    /// The texture file with its large mips, by its place in the file's list.
    pub cache: i32,
    /// By its place in [`FORMATS`].
    pub format: i32,
    pub srgb: bool,
    pub bias: i8,
    pub never_streams: bool,
    /// How many of its mips have an image.
    pub held: u8,
    pub mips: Vec<Mip>,
}

pub struct Mip {
    pub size: i32,
    pub packed: i32,
    /// Where it starts in its texture file, or in the loader's.
    pub place: i64,
    pub width: i16,
    pub height: i16,
    pub flags: i32,
}

/// The loader's file for the DLC folder `dlc`. `data`: the bytes that follow the entries
/// of `textures`, where the places of their mips count from the file's start. `caches`:
/// the texture files they name, each with its identifier.
pub fn write(
    game: Game,
    dlc: &str,
    textures: &[Listed],
    mut data: Vec<u8>,
    caches: &[(String, [u8; 16])],
) -> Result<Vec<u8>, String> {
    let game = match game {
        Game::Le1 => "LE1",
        Game::Le2 => "LE2",
        Game::Le3 => "LE3",
    };
    let start = HEAD + textures.len() * ENTRY;
    let mut out = b"LETEXM".to_vec();
    out.extend(2_u16.to_le_bytes());
    let name: Vec<u8> = format!("{game}{dlc}")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let hash = |sum: u32, byte: &u8| sum.wrapping_mul(0x0100_0193) ^ u32::from(*byte);
    out.extend(name.iter().fold(0x811C_9DC5, hash).to_le_bytes());
    put(&mut out, textures.len() as i32);
    put(&mut out, caches.len() as i32);
    data.resize((start + data.len()).next_multiple_of(16) - start, 0);
    out.extend(((start + data.len()) as u64).to_le_bytes());
    out.resize(HEAD, 0);
    for texture in textures {
        wide(&mut out, &texture.path, 512)?;
        put(&mut out, texture.cache);
        put(&mut out, texture.format);
        out.extend([
            u8::from(texture.srgb),
            texture.bias as u8,
            u8::from(texture.never_streams),
            texture.held,
        ]);
        for mip in &texture.mips {
            put(&mut out, mip.size);
            put(&mut out, mip.packed);
            out.extend(mip.place.to_le_bytes());
            out.extend(mip.width.to_le_bytes());
            out.extend(mip.height.to_le_bytes());
            put(&mut out, mip.flags);
        }
        out.resize(out.len() + (MIPS - texture.mips.len()) * 24, 0);
    }
    out.extend(data);
    for (name, guid) in caches {
        wide(&mut out, name, 128)?;
        out.extend(guid);
    }
    Ok(out)
}

/// The paths of the textures a manifest puts in the place of the game's.
pub fn paths(text: &str) -> Result<Vec<String>, String> {
    let textures = read(text)?.textures.into_iter();
    Ok(textures.map(|texture| texture.path).collect())
}

fn wide(out: &mut Vec<u8>, text: &str, size: usize) -> Result<(), String> {
    let start = out.len();
    text.encode_utf16()
        .for_each(|unit| out.extend(unit.to_le_bytes()));
    if out.len() - start > size - 2 {
        return Err(format!("the name {text} is too long"));
    }
    out.resize(start + size, 0);
    Ok(())
}

/// The file of the DLC `dlc`: every texture of `manifests`, of one that two
/// name the last's. `open`: finds one of the DLC's packages.
pub fn combine(
    game: Game,
    dlc: &str,
    manifests: &[String],
    open: &dyn Fn(&str) -> Result<Package, String>,
) -> Result<Vec<u8>, String> {
    let short = match game {
        Game::Le1 => "LE1",
        Game::Le2 => "LE2",
        Game::Le3 => "LE3",
    };
    let mut textures: Vec<Texture> = Vec::new();
    let mut seen = HashSet::new();
    for text in manifests.iter().rev() {
        let manifest = read(text)?;
        if manifest.game != short {
            return Err(format!(
                "its textures are for {}, not {short}",
                manifest.game
            ));
        }
        let new = manifest.textures.into_iter();
        textures.extend(new.filter(|texture| seen.insert(texture.path.to_lowercase())));
    }
    textures.sort_by_key(|texture| texture.from.to_lowercase());

    // The entries, then the mips, each found once by its bytes.
    let mut entries = Vec::with_capacity(textures.len());
    let mut data: Vec<u8> = Vec::new();
    let start = HEAD + textures.len() * ENTRY;
    let mut known: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut files: Vec<(String, [u8; 16])> = vec![("None".into(), [0; 16])];
    let mut packages: BTreeMap<String, Package> = BTreeMap::new();
    for texture in &textures {
        let from = texture.from.to_lowercase();
        if !packages.contains_key(&from) {
            // The textures of one package follow one another.
            packages.clear();
            packages.insert(from.clone(), open(&texture.from)?);
        }
        let package = &packages[&from];
        let index = package.find_export(&texture.path);
        let index = index.ok_or_else(|| format!("{} holds no {}", texture.from, texture.path))?;
        let entry = entry(
            package, index, texture, start, &mut data, &mut known, &mut files,
        );
        entries.push(entry.map_err(|error| format!("{}: {error}", texture.path))?);
    }
    write(game, dlc, &entries, data, &files)
}

fn entry(
    package: &Package,
    index: i32,
    texture: &Texture,
    start: usize,
    data: &mut Vec<u8>,
    known: &mut HashMap<Vec<u8>, usize>,
    files: &mut Vec<(String, [u8; 16])>,
) -> Result<Listed, String> {
    let class = package.class_name(index);
    if !class.ends_with("Texture2D") && class != "TextureFlipBook" {
        return Err(format!("it is a {class}, not a texture"));
    }
    let bytes = package.data(index)?;
    let from = props::start(package, index, &bytes, Some(&Types::default()))?;
    let (tags, end) = props::tags(package, &bytes, from)?;
    let tag = |name: &str| tags.iter().find(|tag| tag.name.is(name));
    let name = |tag: &Tag, at: usize| -> Result<String, String> {
        let mut r = Reader::new(&bytes, tag.value + at);
        Ok(package.name([r.i32()?, r.i32()?]).to_string())
    };
    let int = |tag: Option<&Tag>| tag.map_or(Ok(0), |tag| Reader::new(&bytes, tag.value).i32());
    let flag = |tag: Option<&Tag>| tag.map(|tag| bytes[tag.value] != 0);
    let format = tag("Format").ok_or("it has no format")?;
    let format = name(format, 0)?;
    let format = FORMATS.iter().position(|known| **known == *format);
    let format = format
        .filter(|&format| format != 0)
        .ok_or("its format is not known")?;
    let mut file = 0;
    if let (Some(of), Some(guid)) = (tag("TextureFileCacheName"), tag("TFCFileGuid")) {
        let of = name(of, 0)?;
        let guid = Reader::new(&bytes, guid.value).array::<16>()?;
        let same = |(known, _): &(String, _)| known.eq_ignore_ascii_case(&of);
        file = files.iter().position(same).unwrap_or_else(|| {
            files.push((of.clone(), guid));
            files.len() - 1
        });
    }

    let mut r = Reader::new(&bytes, end);
    if package.game != Game::Le3 {
        // Its source art, which no shipped texture has.
        r.take(8)?;
        let art = r.count()?;
        r.take(art + 4)?;
    }
    let mut mips = Vec::new();
    let mut held = 0_u8;
    let mut outside = false;
    for _ in 0..r.count()? {
        let storage = r.i32()?;
        let size = r.i32()?;
        let packed = r.i32()?;
        let place = r.i32()?;
        let mut mip = Mip {
            size,
            packed,
            place: i64::from(place),
            width: 0,
            height: 0,
            flags: 0,
        };
        if storage & 1 == 0 {
            let own = r.take(packed as usize)?;
            if storage & !0x20 != 0 {
                return Err(format!("a mip is packed in its package, as {storage:#x}"));
            }
            let at = *known.entry(own.to_vec()).or_insert_with(|| {
                data.extend(own);
                start + data.len() - own.len()
            });
            mip.place = at as i64;
        } else {
            mip.flags = EXTERNAL;
            outside |= storage != 0x21;
        }
        (mip.width, mip.height) = (r.i32()? as i16, r.i32()? as i16);
        // 0x21: a mip the texture lacks.
        held += u8::from(storage != 0x21);
        mips.push(mip);
    }
    if held == 0 || mips.len() > MIPS {
        return Err(format!("it has {held} mips"));
    }
    if file == 0 && outside {
        return Err("it names no texture file for its large mips".into());
    }
    Ok(Listed {
        path: texture.path.clone(),
        cache: file as i32,
        format: format as i32,
        srgb: flag(tag("SRGB")).unwrap_or(true),
        bias: int(tag("InternalFormatLODBias"))? as i8,
        never_streams: flag(tag("NeverStream")).unwrap_or(false),
        held,
        mips,
    })
}
