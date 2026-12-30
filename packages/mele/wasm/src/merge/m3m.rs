//! `.m3m`: what Mod Manager merges into the game's packages, and the scripts
//! and objects it merges.

use std::collections::HashMap;
use std::io::Read;

use serde::Deserialize;
use serde_json::Value;

use super::package::{Game, Reader};

pub struct Merge<'a> {
    pub game: Game,
    pub files: Vec<File>,
    assets: HashMap<String, Asset<'a>>,
}

/// The changes to one package.
#[derive(Deserialize)]
pub struct File {
    pub filename: String,
    /// Every language's package of that name takes them.
    #[serde(default, rename = "applytoalllocalizations")]
    pub all_languages: bool,
    #[serde(default)]
    pub changes: Vec<Change>,
}

/// The changes to one object, applied in the order of the fields.
#[derive(Deserialize)]
pub struct Change {
    #[serde(rename = "entryname")]
    pub entry: String,
    #[serde(default, rename = "assetupdate")]
    pub asset: Option<AssetUpdate>,
    #[serde(default, rename = "classupdate")]
    pub class: Option<ClassUpdate>,
    #[serde(default, rename = "propertyupdates")]
    pub properties: Option<Vec<PropertyUpdate>>,
    #[serde(default, rename = "scriptupdate")]
    pub script: Option<ScriptUpdate>,
    #[serde(default, rename = "sequenceskipupdate")]
    pub skip: Option<SequenceSkip>,
    #[serde(default, rename = "addtoclassorreplace")]
    pub members: Option<ClassMembers>,
    #[serde(default, rename = "disableconfigupdate")]
    pub disable_config: bool,
}

#[derive(Deserialize)]
pub struct AssetUpdate {
    #[serde(rename = "assetname")]
    pub asset: String,
    #[serde(rename = "entryname")]
    pub entry: String,
    #[serde(default, rename = "canmergeasnew")]
    pub new: bool,
}

#[derive(Deserialize)]
pub struct ClassUpdate {
    #[serde(rename = "assetname")]
    pub asset: String,
}

#[derive(Deserialize)]
pub struct PropertyUpdate {
    #[serde(rename = "propertyname")]
    pub name: String,
    #[serde(rename = "propertytype")]
    pub kind: String,
    #[serde(default, rename = "propertyvalue")]
    pub value: Option<String>,
}

#[derive(Deserialize)]
pub struct ScriptUpdate {
    #[serde(default, rename = "scriptfilename")]
    file: Option<String>,
    #[serde(default, rename = "scripttext")]
    text: Option<String>,
}

#[derive(Deserialize)]
pub struct SequenceSkip {
    #[serde(rename = "entrymd5")]
    pub md5: String,
    #[serde(rename = "outboundlinknametouse")]
    pub link: String,
}

#[derive(Deserialize)]
pub struct ClassMembers {
    #[serde(rename = "scriptfilenames")]
    pub files: Vec<String>,
    #[serde(default)]
    scripts: Option<Vec<Option<String>>>,
}

#[derive(Deserialize)]
struct Manifest {
    game: Value,
    files: Vec<File>,
}

struct Asset<'a> {
    packed: Option<usize>,
    size: usize,
    bytes: &'a [u8],
}

/// Unpacks a raw LZMA stream after its five bytes of properties.
fn unpack(packed: &[u8], size: usize) -> Result<Vec<u8>, String> {
    let broken = |error: &dyn std::fmt::Display| format!("it does not unpack: {error}");
    let (head, stream) = packed.split_at_checked(5).ok_or("it does not unpack")?;
    let dictionary = u32::from_le_bytes([head[1], head[2], head[3], head[4]]);
    let mut reader =
        lzma_rust2::LzmaReader::new_with_props(stream, size as u64, head[0], dictionary, None)
            .map_err(|error| broken(&error))?;
    let mut out = Vec::new();
    reader
        .by_ref()
        .take(size as u64)
        .read_to_end(&mut out)
        .map_err(|error| broken(&error))?;
    if out.len() == size {
        Ok(out)
    } else {
        Err(broken(&"it is cut short"))
    }
}

/// Reads the start: the version, and the manifest's text.
fn start(r: &mut Reader<'_>) -> Result<(u8, String), String> {
    if r.take(4)? != b"M3MM" {
        return Err("it is not a merge file".into());
    }
    let version = r.u8()?;
    let manifest = match version {
        1 => r.string()?,
        2 => {
            let size = r.count()?;
            let packed = r.count()?;
            let manifest = unpack(r.take(packed)?, size)?;
            Reader::new(&manifest, 0).string()?
        }
        other => return Err(format!("it is of version {other}, and this reads 1 and 2")),
    };
    Ok((version, manifest))
}

/// The manifest's text.
pub fn manifest(bytes: &[u8]) -> Result<String, String> {
    start(&mut Reader::new(bytes, 0)).map(|(_, manifest)| manifest)
}

/// How much of a merge file its manifest ends in, by its first bytes; none
/// when they are too few to tell. One that is no merge file needs no more.
pub fn start_size(bytes: &[u8]) -> Option<u64> {
    let int = |at: usize| {
        let bytes = bytes.get(at..at + 4)?;
        Some(i32::from_le_bytes(bytes.try_into().ok()?))
    };
    int(9)?;
    Some(match bytes[4] {
        // Text of one byte a letter, or of two.
        1 => {
            9 + int(5).map_or(0, |size| {
                if size < 0 {
                    -2 * i64::from(size)
                } else {
                    size.into()
                }
            })
        }
        2 => 13 + i64::from(int(9)?),
        _ => 0,
    } as u64)
}

/// What a manifest changes: the game, and its packages.
pub fn files(manifest: &str) -> Result<(Game, Vec<File>), String> {
    let manifest: Manifest = serde_json::from_str(manifest.trim_start_matches('\u{feff}'))
        .map_err(|error| format!("its manifest: {error}"))?;
    let game = match &manifest.game {
        Value::String(game) => Game::parse(game),
        Value::Number(game) => match game.as_i64() {
            Some(4) => Some(Game::Le1),
            Some(5) => Some(Game::Le2),
            Some(6) => Some(Game::Le3),
            _ => None,
        },
        _ => None,
    };
    let game = game.ok_or_else(|| format!("it is for the game {}", manifest.game))?;
    Ok((game, manifest.files))
}

impl<'a> Merge<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, String> {
        let mut r = Reader::new(bytes, 0);
        let (version, manifest) = start(&mut r)?;
        let (game, files) = files(&manifest)?;
        let mut assets = HashMap::new();
        for _ in 0..r.count()? {
            if r.take(4)? != b"MMV1" {
                return Err("its assets do not follow one another".into());
            }
            let name = r.string()?;
            let size = r.count()?;
            let packed = version >= 2 && r.u8()? != 0;
            let packed = if packed { Some(r.count()?) } else { None };
            let bytes = r.take(packed.unwrap_or(size))?;
            assets.insert(
                name.to_lowercase(),
                Asset {
                    packed,
                    size,
                    bytes,
                },
            );
        }
        Ok(Self {
            game,
            files,
            assets,
        })
    }

    pub fn asset(&self, name: &str) -> Result<Vec<u8>, String> {
        let asset = self.assets.get(&name.to_lowercase());
        let asset = asset.ok_or_else(|| format!("it holds no {name}"))?;
        match asset.packed {
            Some(_) => unpack(asset.bytes, asset.size).map_err(|error| format!("{name}: {error}")),
            None => Ok(asset.bytes.to_vec()),
        }
    }

    pub fn asset_names(&self) -> impl Iterator<Item = &str> {
        self.assets.keys().map(String::as_str)
    }

    fn text(&self, name: &str) -> Result<String, String> {
        let bytes = self.asset(name)?;
        let text = match &bytes[..] {
            [0xEF, 0xBB, 0xBF, text @ ..] => String::from_utf8_lossy(text).into_owned(),
            [0xFF, 0xFE, wide @ ..] => {
                let units = wide
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u16::from_le_bytes([b[0], b[1]]));
                char::decode_utf16(units)
                    .map(|c| c.unwrap_or('\u{fffd}'))
                    .collect()
            }
            text => String::from_utf8_lossy(text).into_owned(),
        };
        Ok(text)
    }

    pub fn class_text(&self, update: &ClassUpdate) -> Result<String, String> {
        self.text(&update.asset)
    }

    pub fn script_text(&self, update: &ScriptUpdate) -> Result<String, String> {
        match (&update.text, &update.file) {
            (Some(text), _) => Ok(text.clone()),
            (None, Some(file)) => self.text(file),
            (None, None) => Err("a script update names no script".into()),
        }
    }

    /// Each script with its file's name.
    pub fn member_texts(&self, update: &ClassMembers) -> Result<Vec<(String, String)>, String> {
        let texts = update.files.iter().enumerate().map(|(i, file)| {
            let inline = update
                .scripts
                .as_ref()
                .and_then(|scripts| scripts.get(i)?.as_ref());
            Ok((
                file.clone(),
                inline.map_or_else(|| self.text(file), |text| Ok(text.clone()))?,
            ))
        });
        texts.collect()
    }
}

impl File {
    /// The packages these changes are for, and whether the game may lack
    /// them, as it does for the languages that are not installed.
    pub fn targets(&self, game: Game) -> Vec<(String, bool)> {
        const FIRST: [&str; 13] = [
            "INT", "ES", "DE", "RA", "FR", "IT", "PLPC", "JA", "GE", "RU", "FE", "IE", "PL",
        ];
        const OTHERS: [&str; 8] = ["INT", "ESN", "DEU", "RUS", "FRA", "ITA", "POL", "JPN"];
        let languages: &[&str] = if game == Game::Le1 { &FIRST } else { &OTHERS };
        let name = &self.filename;
        let (stem, end) = name.rsplit_once('.').unwrap_or((name, "pcc"));
        let before = stem.rsplit_once('_').map(|(before, _)| before);
        let localized = before.filter(|_| self.all_languages && self.is_for(name));
        let Some(before) = localized else {
            return vec![(name.clone(), false)];
        };
        let all = languages
            .iter()
            .map(|language| (format!("{before}_{language}.{end}"), true));
        all.collect()
    }

    /// Whether these changes are for the package `file`, `SFXGame.pcc` for
    /// one.
    pub fn is_for(&self, file: &str) -> bool {
        if !self.all_languages {
            return self.filename.eq_ignore_ascii_case(file);
        }
        let stem = |name: &str| {
            let name = name.to_ascii_lowercase();
            let name = name.strip_suffix(".pcc").unwrap_or(&name).to_owned();
            match name.rsplit_once('_') {
                Some((stem, language)) if LANGUAGES.contains(&language) => stem.to_owned(),
                _ => name,
            }
        };
        let localized = |name: &str| stem(name).len() + 4 < name.len();
        localized(file) && stem(&self.filename) == stem(file)
    }
}

/// The codes the games' packages end with, one per language.
pub const LANGUAGES: [&str; 20] = [
    "int", "esn", "deu", "rus", "fra", "ita", "pol", "jpn", "es", "de", "ra", "fr", "it", "plpc",
    "ja", "ge", "ru", "fe", "ie", "pl",
];
