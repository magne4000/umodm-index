//! The DLC folder umodm makes for the textures of `.mem` files: what has the game load
//! it, and the list of them that LE Texture Override reads. The loader takes a texture
//! from the folder mounted last, and this one is past any mod's. So the list leaves out
//! those that a later mod of the player's order has in a DLC folder of its own.

use std::collections::BTreeMap;

use super::extra::Folder;
use super::package::{Game, Reader};
use super::textures::{self, ENTRY, HEAD, Listed, Mip};
use super::{config, known};
use crate::mem::{self, List};

/// Just before Mod Manager's, which has packages and no textures.
pub const FOLDER: Folder = Folder {
    name: "DLC_MOD_UMODM_TEXTURES",
    module: 48956,
    priority: 45823,
    title: "umodm textures",
    title_id: 1_928_305_430,
};

/// The file the loader reads in a DLC folder.
pub const OVERRIDES: &str = "CombinedTextureOverrides.btp";

const LANGUAGES: [&str; 8] = ["INT", "ESN", "DEU", "RUS", "FRA", "ITA", "POL", "JPN"];

/// The name of the texture file number `at` with the identifier `guid`. The third game
/// takes only names that start so; none ends like a number, which the games read apart
/// from a name.
pub fn file(guid: &str, at: usize) -> String {
    let guid = guid.get(..8).unwrap_or(guid).to_ascii_uppercase();
    format!("Textures_{}_T{guid}N{at}", FOLDER.name)
}

/// The files that have `game` load the folder, by their paths there.
pub fn files(game: Game) -> Vec<String> {
    let title = match game {
        Game::Le1 => return vec!["AutoLoad.ini".into()],
        Game::Le2 => format!("DLC_{}", FOLDER.module),
        Game::Le3 => FOLDER.name.to_owned(),
    };
    let mut names = vec![
        "Mount.dlc".to_owned(),
        match game {
            Game::Le3 => format!("Default_{}.bin", FOLDER.name),
            _ => "BIOEngine.ini".to_owned(),
        },
    ];
    names.extend(LANGUAGES.map(|language| format!("{title}_{language}.tlk")));
    let inside = |name| format!("CookedPCConsole/{name}");
    names.into_iter().map(inside).collect()
}

/// The bytes of one of [`files`].
pub fn make(game: Game, name: &str) -> Result<Vec<u8>, String> {
    let lower = name.to_ascii_lowercase();
    match &*lower {
        "autoload.ini" => Ok(format!(
            "[ME1DLCMOUNT]\r\nModName={}\r\nModMount={}\r\n",
            FOLDER.title, FOLDER.priority
        )
        .into_bytes()),
        "mount.dlc" => Ok(FOLDER.mount(game)),
        "bioengine.ini" => Ok(FOLDER.engine(&[]).into_bytes()),
        _ if lower.ends_with(".bin") => Ok(config::write_compiled(&FOLDER.settings())),
        _ => match lower.strip_suffix(".tlk") {
            Some(name) => Ok(FOLDER.titles(game, name.rsplit('_').next().unwrap_or_default())),
            None => Err(format!("{}: {name}: no merge makes it", FOLDER.name)),
        },
    }
}

/// What a mod has for the list, in the player's order.
pub enum Brought<'a> {
    /// The textures of a `.mem`: its list, and its images at hand.
    Mem(List, &'a [u8]),
    /// The paths of those a DLC folder replaces itself.
    Folder(Vec<String>),
}

/// The loader's list for the folder: each texture by the last mod that has it.
pub fn overrides(game: Game, mods: &[Brought<'_>]) -> Result<Vec<u8>, String> {
    let rows = known::table(game);
    let mut paths: BTreeMap<u32, Vec<&known::Row>> = BTreeMap::new();
    for row in &rows {
        paths.entry(row.crc).or_default().push(row);
    }
    // Each path, with its mod and its texture there.
    let mut last: BTreeMap<String, (&known::Row, usize, usize)> = BTreeMap::new();
    for (at, from) in mods.iter().enumerate() {
        match from {
            Brought::Mem(list, _) => {
                for (texture, own) in list.textures.iter().enumerate() {
                    for row in paths.get(&own.crc).into_iter().flatten() {
                        last.insert(row.path.to_lowercase(), (row, at, texture));
                    }
                }
            }
            Brought::Folder(paths) => {
                for path in paths {
                    last.remove(&path.to_lowercase());
                }
            }
        }
    }

    let mut caches: Vec<(String, [u8; 16])> = Vec::new();
    let mut listed = Vec::with_capacity(last.len());
    let mut data: Vec<u8> = Vec::new();
    let start = HEAD + last.len() * ENTRY;
    let mut placed: BTreeMap<(usize, u64), usize> = BTreeMap::new();
    for (row, at, texture) in last.into_values() {
        let Brought::Mem(list, images) = &mods[at] else {
            continue;
        };
        let texture = &list.textures[texture];
        let guid = list
            .files
            .get(texture.file)
            .ok_or("a texture file is missing")?;
        let name = file(guid, texture.file);
        let cache = match caches.iter().position(|(known, _)| *known == name) {
            Some(known) => known,
            None => {
                let bytes = mem::guid_bytes(guid)?;
                let bytes = bytes.try_into().map_err(|_| "an identifier is damaged")?;
                caches.push((name, bytes));
                caches.len() - 1
            }
        };
        let mut mips = Vec::with_capacity(texture.images.len());
        for image in &texture.images {
            let mut place = image.place;
            if image.at_hand {
                let known = placed.get(&(at, place)).copied();
                place = match known {
                    Some(known) => known,
                    None => {
                        let mut r = Reader::new(images, place as usize);
                        let own = r.take(image.packed as usize)?;
                        let here = start + data.len();
                        data.extend(own);
                        placed.insert((at, place), here);
                        here
                    }
                } as u64;
            }
            mips.push(Mip {
                size: image.size as i32,
                packed: image.packed as i32,
                place: place as i64,
                width: image.width as i16,
                height: image.height as i16,
                flags: match (image.at_hand, image.packed == image.size) {
                    (false, _) => textures::EXTERNAL,
                    (true, true) => 0,
                    (true, false) => textures::PACKED,
                },
            });
        }
        listed.push(Listed {
            path: row.path.clone(),
            // None is the first.
            cache: cache as i32 + 1,
            format: i32::from(texture.format),
            srgb: row.srgb,
            // As Mass Effect Modder sets it: the largest image shows, whatever size the
            // game's settings allow textures of its kind.
            bias: -10,
            never_streams: textures::FORMATS[usize::from(texture.format)] == "PF_G8",
            held: mips.len() as u8,
            mips,
        });
    }
    let none = ("None".to_owned(), [0; 16]);
    let caches: Vec<_> = std::iter::once(none).chain(caches).collect();
    textures::write(game, FOLDER.name, &listed, data, &caches)
}

/// The paths of the textures in the start of `bytes`, a loader's list made before.
pub fn listed(bytes: &[u8]) -> Result<Vec<String>, String> {
    let mut r = Reader::new(bytes, 0);
    if r.take(6)? != b"LETEXM" {
        return Err("it is not a list of LE Texture Override".into());
    }
    r.at = 12;
    let count = r.count()?;
    let paths = (0..count).map(|at| {
        let path = Reader::new(bytes, HEAD + at * ENTRY).take(512)?;
        let units = path
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b));
        let units: Vec<u16> = units.take_while(|unit| *unit != 0).collect();
        Ok(String::from_utf16_lossy(&units))
    });
    paths.collect()
}

/// How much of such a list has the paths.
pub fn listed_end(bytes: &[u8]) -> Option<u64> {
    let count = Reader::new(bytes, 12).count().ok()?;
    Some((HEAD + count * ENTRY) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::tests::{dxt1, mem, open, streams};
    use crate::mem::{IMAGES_AT_HAND, LIST};

    #[test]
    fn the_last_mod_of_the_order_has_a_texture() {
        let row = streams(Game::Le3);
        let made = |side| {
            let image = dxt1(side, side);
            let files = open(&mem(3, &[(0x5344_4446, "A", 0, row.crc, image)])).unwrap();
            (files[LIST].clone(), files[IMAGES_AT_HAND].clone())
        };
        let [small, large] = [made(64), made(512)];
        let mem = |(list, images): &'static (Vec<u8>, Vec<u8>)| {
            Brought::Mem(serde_json::from_slice(list).unwrap(), images)
        };
        let [small, large]: [&'static _; 2] = [small, large].map(|made| &*Box::leak(made.into()));
        let folder = || Brought::Folder(vec![row.path.to_uppercase(), "Other.Path".into()]);

        let with = |mods: &[Brought<'_>]| overrides(Game::Le3, mods).unwrap();
        let out = with(&[folder(), mem(small), mem(large)]);
        let paths = listed(&out).unwrap();
        // An image may have several paths.
        assert!(paths.contains(&row.path));
        assert_eq!(listed_end(&out), Some((HEAD + paths.len() * ENTRY) as u64));
        let mut r = Reader::new(&out, HEAD + 512);
        let (cache, _, _) = (r.i32().unwrap(), r.i32().unwrap(), r.u8().unwrap());
        assert_eq!((cache, r.u8().unwrap() as i8), (1, -10));
        assert_eq!((r.u8(), r.u8()), (Ok(0), Ok(8)));
        // 512, in its texture file.
        r.take(8).unwrap();
        assert!(r.u64().unwrap() >= 16);
        assert_eq!((r.u16(), r.u16(), r.i32()), (Ok(512), Ok(512), Ok(4)));
        // 4 by 4 is in the list itself.
        r.at = HEAD + 524 + 7 * 24 + 8;
        let place = r.u64().unwrap() as usize;
        assert_eq!(out[place..place + 8], [7; 8]);

        // A later folder has the texture itself.
        assert!(listed(&with(&[mem(small), folder()])).unwrap().is_empty());
        let again = with(&[mem(large), folder(), mem(small)]);
        assert_eq!(Reader::new(&again, HEAD + 512 + 11).u8(), Ok(5));
    }

    #[test]
    fn each_file_of_the_folder_is_made() {
        for game in [Game::Le1, Game::Le2, Game::Le3] {
            for file in files(game) {
                let name = file.rsplit('/').next().unwrap();
                assert!(!make(game, name).unwrap().is_empty(), "{file}");
            }
        }
        assert!(make(Game::Le3, "a.pcc").is_err());
        let name = super::file("0123456789abcdef", 2);
        assert_eq!(name, "Textures_DLC_MOD_UMODM_TEXTURES_T01234567N2");
    }
}
