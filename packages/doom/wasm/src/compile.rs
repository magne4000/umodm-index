//! The `wad` format: a Doom mod, compiled to the Mod JSON umodm reads (SPEC
//! §12 `[[mod]]`).
//!
//! A WAD is a header, `IWAD` or `PWAD`, its number of lumps and where their
//! list lies, then that list, sixteen bytes a lump, its name in the last
//! eight (https://doomwiki.org/wiki/WAD). A map is a lump named `E1M1` or
//! `MAP01` with its `THINGS` after it: the first names are DOOM's, the second
//! DOOM II's, and the game must be started on the WAD of the right one, or it
//! never shows the maps. A pack for TNT or Plutonia has DOOM II's names, and
//! only its text file says which it is for, in the fields of the idgames
//! template (https://www.doomworld.com/idgames/api/).
//!
//! The archive's WADs and patches are all loaded, each one the user may turn
//! off. Files of one name in several folders are variants of one another.

use std::collections::BTreeMap;

use serde::Serialize;

/// The Mod JSON this format returns.
#[derive(Debug, Default, Serialize)]
pub struct Mod {
    /// Empty for umodm to fill.
    pub id: String,
    /// The text file's title; empty for umodm to fill.
    pub name: String,
    pub files: Vec<Placed>,
    #[serde(rename = "choice", skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    #[serde(rename = "option", skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ModOption>,
    #[serde(rename = "launch", skip_serializing_if = "Vec::is_empty")]
    pub launches: Vec<Launch>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// A file and where it lands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Placed {
    pub file: String,
    pub to: String,
}

#[derive(Debug, Serialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub default: String,
    pub values: Vec<Value>,
}

#[derive(Debug, Serialize)]
pub struct Value {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct ModOption {
    pub id: String,
    pub files: Vec<Placed>,
    pub when: Vec<BTreeMap<String, Vec<String>>>,
}

#[derive(Debug, Serialize)]
pub struct Launch {
    pub args: Vec<String>,
    pub when: Vec<BTreeMap<String, Vec<String>>>,
}

/// The games DOOM + DOOM II starts, by the WAD that holds each.
const GAMES: [(&str, &str, &str); 4] = [
    ("doom", "The Ultimate DOOM", "doom.wad"),
    ("doom2", "DOOM II", "doom2.wad"),
    ("tnt", "TNT: Evilution", "tnt.wad"),
    ("plutonia", "The Plutonia Experiment", "plutonia.wad"),
];

/// The choice of the game to start, and its value that leaves it to the other
/// mods.
const GAME: &str = "game";
const ANY: &str = "any";

/// Lumps of other engines, which this one passes over: "no fancy features from
/// gzdoom etc. and no support for ZSCRIPT/DECORATE"
/// (https://steamcommunity.com/sharedfiles/filedetails?id=3315047615).
const FOREIGN: [&str; 5] = ["DECORATE", "ZSCRIPT", "TEXTMAP", "EDF", "ACS_END"];

/// `length` bytes at `offset` of the artifact's file; none when they are asked
/// for and not read yet.
pub type Read<'a> = dyn Fn(&str, u64, u64) -> Option<Vec<u8>> + 'a;

/// What a WAD holds.
#[derive(Debug, Default)]
struct Wad {
    /// Its maps are named as DOOM's.
    episodes: bool,
    /// Its maps are named as DOOM II's.
    numbered: bool,
    /// The lumps only other engines read.
    foreign: Vec<&'static str>,
}

/// Compiles the artifact whose files are `paths`, `texts` its text files.
/// `None`: no WAD, no patch. What it returns counts only once `read` gave every
/// range.
pub fn compile(paths: &[&str], texts: &[&[u8]], read: &Read<'_>) -> Result<Option<Mod>, String> {
    let with = |extensions: &[&str]| -> Vec<&str> {
        let mut found: Vec<&str> = paths
            .iter()
            .copied()
            .filter(|path| extensions.iter().any(|ext| extension(path) == *ext))
            .collect();
        found.sort_unstable();
        found
    };
    let mut notes = Vec::new();
    let mut parts: Vec<&str> = Vec::new();
    let mut wads: Vec<(&str, Wad)> = Vec::new();
    for path in with(&["wad"]) {
        match read_wad(path, read) {
            Ok(Some(wad)) => {
                parts.push(path);
                wads.push((path, wad));
            }
            Ok(None) => {}
            Err(why) => notes.push(format!("{path} was not installed because {why}")),
        }
    }
    let patches = with(&["deh", "bex"]);
    parts.extend(&patches);
    let packages = with(&["pk3", "pk7", "ipk3", "pkz"]);
    if parts.is_empty() {
        return match packages.first() {
            Some(path) => Err(format!(
                "{path} only works with GZDoom and other source ports. DOOM + DOOM II needs WAD \
                 files or DeHackEd patches"
            )),
            None if notes.is_empty() => Ok(None),
            None => Err(format!("nothing to install: {}", notes.join("; "))),
        };
    }
    notes.extend(packages.iter().map(|path| {
        format!("{path} was not installed because it only works with GZDoom and other source ports")
    }));
    for (path, wad) in &wads {
        if !wad.foreign.is_empty() {
            notes.push(format!(
                "parts of {path} only work with GZDoom and other source ports ({})",
                wad.foreign.join(", ")
            ));
        }
    }

    // The mod's own folder keeps its files apart from another's of the same
    // name: that of its first WAD with maps, else of its first file.
    let main = wads
        .iter()
        .find(|(_, wad)| wad.episodes || wad.numbered)
        .map_or(parts[0], |(path, _)| path);
    let folder = stem(main);
    let place = |path: &str| Placed {
        file: path.to_owned(),
        to: format!("game:mods/{folder}/{}", file_name(path)),
    };

    let about = About::read(texts);
    let mut out = Mod {
        name: about.title.unwrap_or_default(),
        notes,
        ..Mod::default()
    };
    // Files of one name are variants, wherever they lie.
    let mut groups: Vec<Vec<&str>> = Vec::new();
    for &path in &parts {
        let same =
            |group: &&mut Vec<&str>| file_name(group[0]).eq_ignore_ascii_case(file_name(path));
        match groups.iter_mut().find(same) {
            Some(group) => group.push(path),
            None => groups.push(vec![path]),
        }
    }
    if let [group] = &groups[..]
        && let [only] = group[..]
    {
        out.files.push(place(only));
    } else {
        let alone = groups.len() == 1;
        for group in &groups {
            let id = file_name(group[0]).to_lowercase();
            let mut values: Vec<Value> = group
                .iter()
                .map(|path| Value {
                    id: if group.len() == 1 {
                        "yes".into()
                    } else {
                        (*path).into()
                    },
                    name: if group.len() == 1 {
                        "Yes".into()
                    } else {
                        (*path).into()
                    },
                })
                .collect();
            for (path, value) in group.iter().zip(&values) {
                out.options.push(ModOption {
                    id: (*path).into(),
                    files: vec![place(path)],
                    when: vec![BTreeMap::from([(id.clone(), vec![value.id.clone()])])],
                });
            }
            if !alone {
                values.push(Value {
                    id: "no".into(),
                    name: "No".into(),
                });
            }
            out.choices.push(Choice {
                name: format!("Load {}", file_name(group[0])),
                default: values[0].id.clone(),
                id,
                values,
            });
        }
    }

    // The game its maps are for; a mod without maps runs on any, unless the
    // user says which.
    let numbered = wads.iter().any(|(_, wad)| wad.numbered);
    let episodes = wads.iter().any(|(_, wad)| wad.episodes);
    let default = match (numbered, episodes) {
        (true, _) => about.game.unwrap_or("doom2"),
        (false, true) => "doom",
        (false, false) => ANY,
    };
    if numbered && episodes {
        out.notes.push(
            "the mod has maps for DOOM and DOOM II. Only the maps of the game you start are \
             available"
                .into(),
        );
    }
    let mut values: Vec<Value> = GAMES
        .iter()
        .map(|(id, name, _)| Value {
            id: (*id).into(),
            name: (*name).into(),
        })
        .collect();
    if default == ANY {
        values.insert(
            0,
            Value {
                id: ANY.into(),
                name: "The game your other mods need".into(),
            },
        );
    }
    out.choices.push(Choice {
        id: GAME.into(),
        name: "Game to start".into(),
        default: default.into(),
        values,
    });
    out.launches = GAMES
        .iter()
        .map(|(id, _, wad)| Launch {
            args: vec!["-iwad".into(), (*wad).into()],
            when: vec![BTreeMap::from([(GAME.into(), vec![(*id).into()])])],
        })
        .collect();
    Ok(Some(out))
}

/// Reads the WAD at `path`; `Ok(None)` while its bytes are not read, `Err` why
/// it is not one.
fn read_wad(path: &str, read: &Read<'_>) -> Result<Option<Wad>, String> {
    let Some(header) = read(path, 0, 12) else {
        return Ok(None);
    };
    if header.len() < 12 || !(header.starts_with(b"IWAD") || header.starts_with(b"PWAD")) {
        return Err("it is not a WAD file".into());
    }
    let number = |at: usize| {
        u64::from(u32::from_le_bytes([
            header[at],
            header[at + 1],
            header[at + 2],
            header[at + 3],
        ]))
    };
    let length = number(4) * 16;
    let Some(list) = read(path, number(8), length) else {
        return Ok(None);
    };
    if (list.len() as u64) < length {
        return Err("it is damaged (unexpected end of file)".into());
    }
    let lumps: Vec<String> = list
        .as_chunks::<16>()
        .0
        .iter()
        .map(|lump| {
            let name = lump[8..]
                .split(|&byte| byte == 0)
                .next()
                .unwrap_or_default();
            String::from_utf8_lossy(name).to_ascii_uppercase()
        })
        .collect();
    let mut wad = Wad::default();
    for (at, name) in lumps.iter().enumerate() {
        if let Some(foreign) = FOREIGN.iter().find(|foreign| name == *foreign)
            && !wad.foreign.contains(foreign)
        {
            wad.foreign.push(foreign);
        }
        let map = lumps
            .get(at + 1)
            .is_some_and(|next| next == "THINGS" || next == "TEXTMAP");
        if map {
            let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
            wad.numbered |= name.strip_prefix("MAP").is_some_and(digits);
            wad.episodes |= name
                .strip_prefix('E')
                .and_then(|rest| rest.split_once('M'))
                .is_some_and(|(episode, map)| digits(episode) && digits(map));
        }
    }
    Ok(Some(wad))
}

/// What a mod's text file says of it.
#[derive(Debug, Default)]
struct About {
    title: Option<String>,
    /// The game its maps are for, when it is TNT or Plutonia: their names say
    /// DOOM II.
    game: Option<&'static str>,
}

impl About {
    /// Reads the fields of the idgames template, `Title : Sunlust`, in the
    /// first text that has a title.
    fn read(texts: &[&[u8]]) -> Self {
        let mut about = Self::default();
        for text in texts {
            let text = String::from_utf8_lossy(text);
            let field = |names: &[&str]| {
                text.lines().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    let name = name.trim().to_lowercase();
                    let value = value.trim();
                    (names.contains(&name.as_str()) && !value.is_empty()).then(|| value.to_owned())
                })
            };
            let Some(title) = field(&["title"]) else {
                continue;
            };
            let game = field(&["iwad needed", "required iwad", "iwad"])
                .or_else(|| field(&["game"]))
                .unwrap_or_default()
                .to_lowercase();
            about.title = Some(title);
            about.game = if game.contains("plutonia") {
                Some("plutonia")
            } else if game.contains("tnt") || game.contains("evilution") {
                Some("tnt")
            } else {
                None
            };
            break;
        }
        about
    }
}

/// A path's extension, in lowercase.
fn extension(path: &str) -> String {
    file_name(path)
        .rsplit_once('.')
        .map_or_else(String::new, |(_, ext)| ext.to_ascii_lowercase())
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn stem(path: &str) -> &str {
    let name = file_name(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAD holding empty lumps of these names.
    fn wad(lumps: &[&str]) -> Vec<u8> {
        let mut out = b"PWAD".to_vec();
        out.extend(u32::try_from(lumps.len()).unwrap().to_le_bytes());
        out.extend(12u32.to_le_bytes());
        for lump in lumps {
            out.extend([0; 8]);
            let mut name = lump.as_bytes().to_vec();
            name.resize(8, 0);
            out.extend(name);
        }
        out
    }

    fn run(files: &[(&str, Vec<u8>)]) -> Result<Option<Mod>, String> {
        let paths: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
        let texts: Vec<&[u8]> = files
            .iter()
            .filter(|(path, _)| path.ends_with(".txt"))
            .map(|(_, bytes)| bytes.as_slice())
            .collect();
        compile(&paths, &texts, &|path, offset, length| {
            let (_, bytes) = files.iter().find(|(own, _)| *own == path)?;
            let from = usize::try_from(offset).unwrap().min(bytes.len());
            let to = (from + usize::try_from(length).unwrap()).min(bytes.len());
            Some(bytes[from..to].to_vec())
        })
    }

    fn game(files: &[(&str, Vec<u8>)]) -> String {
        let compiled = run(files).unwrap().unwrap();
        compiled.choices.last().unwrap().default.clone()
    }

    #[test]
    fn the_maps_say_which_game_starts() {
        let doom = wad(&["E1M1", "THINGS", "LINEDEFS"]);
        let doom2 = wad(&["MAP01", "THINGS", "LINEDEFS"]);
        assert_eq!(game(&[("a.wad", doom.clone())]), "doom");
        assert_eq!(game(&[("a.wad", doom2.clone())]), "doom2");
        // A lump that only looks like a map is none.
        assert_eq!(game(&[("a.wad", wad(&["MAP01", "SHTGA0"]))]), "any");
        let text =
            b"Title      : Made Up 2\r\nGame: DOOM2\r\nIWAD needed : Plutonia.wad\r\n".to_vec();
        let pack = [("a.wad", doom2), ("a.txt", text.clone())];
        assert_eq!(game(&pack), "plutonia");
        assert_eq!(run(&pack).unwrap().unwrap().name, "Made Up 2");
        // Its text cannot make DOOM's maps Plutonia's.
        assert_eq!(game(&[("a.wad", doom), ("a.txt", text)]), "doom");
    }

    #[test]
    fn files_of_one_name_are_variants_and_the_others_can_be_left_out() {
        let maps = wad(&["MAP01", "THINGS"]);
        let compiled = run(&[
            ("Boom/pack.wad", maps.clone()),
            ("Vanilla/PACK.wad", maps),
            ("hud.wad", wad(&["STBAR"])),
            ("pack.deh", b"Patch File".to_vec()),
        ])
        .unwrap()
        .unwrap();
        assert!(compiled.files.is_empty());
        let choices: Vec<(&str, Vec<&str>)> = compiled
            .choices
            .iter()
            .map(|c| {
                (
                    c.id.as_str(),
                    c.values.iter().map(|v| v.id.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            choices[..3],
            [
                ("pack.wad", vec!["Boom/pack.wad", "Vanilla/PACK.wad", "no"]),
                ("hud.wad", vec!["yes", "no"]),
                ("pack.deh", vec!["yes", "no"]),
            ]
        );
        assert_eq!(compiled.options[3].files[0].to, "game:mods/pack/pack.deh");
    }

    #[test]
    fn what_the_game_does_not_read_is_named() {
        let error = run(&[("mod.pk3", Vec::new())]).unwrap_err();
        assert!(error.contains("source port"), "{error}");
        let error = run(&[("mod.wad", b"PK\x03\x04 not a WAD".to_vec())]).unwrap_err();
        let why = "mod.wad was not installed because it is not a WAD file";
        assert!(error.contains(why), "{error}");
        let cut = wad(&["MAP01", "THINGS"])[..20].to_vec();
        let error = run(&[("mod.wad", cut)]).unwrap_err();
        assert!(error.contains("unexpected end of file"), "{error}");
        let compiled = run(&[
            ("mod.wad", wad(&["DECORATE", "ZSCRIPT", "ZSCRIPT"])),
            ("mod.pk3", Vec::new()),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(compiled.notes.len(), 2, "{:?}", compiled.notes);
        assert!(compiled.notes[1].contains("(DECORATE, ZSCRIPT)"));
        assert!(run(&[("readme.txt", Vec::new())]).unwrap().is_none());
    }
}
