//! The `mod` format: a ModEngine2 mod folder, as players lay it out in
//! `Game/mod/`.
//!
//! **What it claims.** ModEngine2 serves a game file from the mod folder
//! when the folder holds it at the path the game's archives give it: its
//! asset folders (`parts/`, `chr/`, `msg/`, ...) and `regulation.bin`
//! (https://github.com/soulsmods/ModEngine2/blob/main/installer/dist/config_eldenring.toml,
//! whose default mod folder is `mod`). The mod folder is the first of the
//! artifact's root, `mod/` and `Game/mod/` (the wrappers mod archives use),
//! then the same under the artifact's one top folder when every file lies in
//! one (an archive named after its mod, `Mod Name/mod/...`), and in that one's,
//! and so on, that holds `regulation.bin` or a file inside one of the game's top-level
//! asset folders, the folders of Elden Ring's archives as UXM's file list
//! names them, `sd/` being its sound archive
//! (https://github.com/Nordgaren/UXM-Selective-Unpack/blob/master/UXM/res/EldenRingDictionary.txt).
//! An artifact without one, such as a DLL mod, is not this format: it takes
//! the plane's `raw_layout`, as before. Nor is one with a FOMOD installer, or
//! with several mod folders to pick from: umodm reads those, and asks this
//! format which rows each option's files merge.
//!
//! **What it compiles.** Every file of the mod folder is a member; a wrapper
//! folder is the mod's `strip`, so a member lands in `Game/mod/` as it would
//! from the folder itself. A file outside the mod folder, such as a bundled
//! copy of ModEngine2 or a readme beside `mod/`, is left out with a note:
//! ModEngine2 reads only the mod folder, and umodm installs ModEngine2
//! itself. The mod folder's `regulation.bin` is also a merge into
//! `Game/mod/regulation.bin`: its records are the param rows it adds,
//! changes or removes against the installation's `Game/regulation.bin`,
//! named `<Param>:<id>` (`#<n>` for the n-th further row of one id), so two
//! mods changing different rows both apply, and of two changing one row the
//! later in the regulation plane's order wins it.

use serde::Serialize;

use crate::regulation::{self, Error, Regulation};

/// The installation's regulation, the format's input.
pub const BASE: &str = "game:Game/regulation.bin";
/// The file the merges write: ModEngine2's mod folder's regulation.
pub const TARGET: &str = "game:Game/mod/regulation.bin";

/// The folders a mod folder may wrap its files in, as mod archives do, in
/// the order they are tried.
pub const ROOTS: [&str; 3] = ["", "mod", "Game/mod"];

/// Elden Ring's top-level asset folders: those of its `data0` to `data3`
/// and DLC archives in UXM's file list, and `sd`, its sound archive.
const ASSET_FOLDERS: [&str; 21] = [
    "action",
    "asset",
    "chr",
    "cutscene",
    "event",
    "expression",
    "font",
    "map",
    "material",
    "menu",
    "movie",
    "msg",
    "mtd",
    "other",
    "param",
    "parts",
    "script",
    "sd",
    "sfx",
    "shader",
    "sound",
];

/// The mod JSON this format returns (SPEC §12 `[[mod]]`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Mod {
    /// Empty: the host takes the artifact's name.
    pub id: String,
    /// Empty: the host takes the artifact's name.
    pub name: String,
    /// The mod folder's files.
    pub files: Vec<String>,
    /// The wrapper folder the mod folder sits in, when it has one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub strip: Vec<String>,
    /// What the format left out.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// The regulation's rows, when it changes any.
    #[serde(rename = "merge", skip_serializing_if = "Vec::is_empty")]
    pub merges: Vec<Merge>,
}

/// A `[[mod.merge]]`: the rows a mod's regulation.bin changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Merge {
    pub target: String,
    pub records: Vec<String>,
    /// The member that holds them, the mod's regulation.bin.
    pub members: Vec<String>,
}

/// Whether `path` lies in the folder `root` (`""`: everywhere), compared
/// ignoring case as Windows does; the path under it when it does.
fn under<'p>(path: &'p str, root: &str) -> Option<&'p str> {
    if root.is_empty() {
        return Some(path);
    }
    let rest = path.get(root.len()..)?.strip_prefix('/')?;
    path[..root.len()]
        .eq_ignore_ascii_case(root)
        .then_some(rest)
}

/// Whether a path under a mod folder is one ModEngine2 serves to the game.
fn is_game_file(rel: &str) -> bool {
    if rel.eq_ignore_ascii_case("regulation.bin") {
        return true;
    }
    rel.split_once('/').is_some_and(|(folder, _)| {
        ASSET_FOLDERS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(folder))
    })
}

/// The folder in `top` that every path lies in, when there is one, from the
/// artifact's top on.
fn next_folder<'p>(paths: &'p [String], top: &str) -> Option<&'p str> {
    let first = paths.first()?;
    let from = if top.is_empty() { 0 } else { top.len() + 1 };
    let folder = &first[..from + first.get(from..)?.find('/')?];
    paths
        .iter()
        .all(|path| under(path, folder).is_some())
        .then_some(folder)
}

/// Whether the artifact holds a FOMOD installer, XML or a script. It says
/// where the files go, so umodm reads it, then asks this format about the
/// files of each of its options (PLUGINS.md §7.1).
pub fn has_installer(paths: &[String]) -> bool {
    paths.iter().any(|path| {
        let mut parts = path.rsplit('/');
        let file = parts.next().unwrap_or_default().to_ascii_lowercase();
        parts
            .next()
            .is_some_and(|folder| folder.eq_ignore_ascii_case("fomod"))
            && (file == "moduleconfig.xml" || file.ends_with(".cs"))
    })
}

/// The mod folder of an artifact: the first of [`ROOTS`] holding a game
/// file, then the same under each folder that holds the whole artifact, from
/// its top down, as the artifact spells it.
pub fn mod_folder(paths: &[String]) -> Option<String> {
    let find = |top: &str| {
        ROOTS.iter().find_map(|root| {
            let root = match (top, *root) {
                ("", root) => root.to_owned(),
                (top, "") => top.to_owned(),
                (top, root) => format!("{top}/{root}"),
            };
            paths.iter().find_map(|path| {
                let rel = under(path, &root)?;
                is_game_file(rel).then(|| {
                    path[..path.len() - rel.len()]
                        .trim_end_matches('/')
                        .to_owned()
                })
            })
        })
    };
    let mut top = "";
    loop {
        if let Some(found) = find(top) {
            return Some(found);
        }
        top = next_folder(paths, top)?;
    }
}

/// Why the format refuses an artifact.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The bytes of the mod folder's regulation.bin were not given.
    Unread(String),
    /// The mod ships a regulation.bin and the installation's is not given.
    NoInstallation,
    /// The mod's or the installation's regulation does not decode.
    Regulation { which: &'static str, error: Error },
    /// The mod's regulation was built for a game whose params have another
    /// layout.
    Incompatible { param: String, detail: String },
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unread(path) => write!(f, "{path} is listed but its bytes were not given"),
            Self::NoInstallation => f.write_str(
                "the mod ships a regulation.bin: reading which params it changes needs the \
                 game's own Game/regulation.bin; add the Elden Ring installation first",
            ),
            Self::Regulation { which, error } => write!(f, "{which} does not read: {error}"),
            Self::Incompatible { param, detail } => write!(
                f,
                "the mod's regulation.bin does not fit this game's: its {param} has {detail}; \
                 the mod was made for another version of Elden Ring"
            ),
        }
    }
}

/// The regulation's version: the binder's 8 version bytes, ASCII digits in
/// Elden Ring's (Engine Wiki, "Elden Ring / Regulation").
fn version(regulation: &Regulation) -> String {
    String::from_utf8_lossy(&regulation.header.version)
        .trim_end_matches('\0')
        .to_owned()
}

/// The left-out part of `path`: the path down to the first folder that is
/// not one of the mod folder's (`Game/modengine2/`), or the file itself.
fn outside_part<'p>(path: &'p str, root: &str) -> &'p str {
    let mut root_parts = root.split('/').filter(|part| !part.is_empty());
    let mut end = 0;
    for part in path.split('/') {
        end += part.len();
        if end == path.len() {
            return path;
        }
        end += 1;
        if !root_parts
            .next()
            .is_some_and(|known| known.eq_ignore_ascii_case(part))
        {
            return &path[..end];
        }
    }
    path
}

/// Compiles an artifact: `paths`, every file; `read`, the bytes of a file
/// by its path, the artifact's or [`BASE`], the installation's regulation,
/// when given. `None` when the artifact is no mod folder.
pub fn compile<'a>(
    paths: &[String],
    read: impl Fn(&str) -> Option<&'a [u8]>,
) -> Result<Option<Mod>, Refusal> {
    let Some(root) = mod_folder(paths) else {
        return Ok(None);
    };
    let mut compiled = Mod::default();
    if !root.is_empty() {
        compiled.strip.push(root.clone());
    }
    // In path order, whatever order the artifact lists them in.
    let mut sorted: Vec<&String> = paths.iter().collect();
    sorted.sort_unstable();
    let mut left_out: Vec<(&str, usize)> = Vec::new();
    let mut regulation_member = None;
    for path in sorted {
        match under(path, &root) {
            Some(rel) => {
                if rel.eq_ignore_ascii_case("regulation.bin") {
                    regulation_member = Some(path.clone());
                }
                compiled.files.push(path.clone());
            }
            None => {
                let part = outside_part(path, &root);
                match left_out.iter_mut().find(|(known, _)| *known == part) {
                    Some((_, count)) => *count += 1,
                    None => left_out.push((part, 1)),
                }
            }
        }
    }
    let shown = if root.is_empty() {
        String::new()
    } else {
        format!("{root}/")
    };
    for (part, count) in left_out {
        let what = if part.ends_with('/') {
            format!("{part} ({count} file{})", if count == 1 { "" } else { "s" })
        } else {
            part.to_owned()
        };
        compiled.notes.push(format!(
            "left out {what}: it lies outside the mod folder {shown}, the only one ModEngine2 reads"
        ));
    }

    if let Some(member) = regulation_member {
        let bytes = read(&member).ok_or_else(|| Refusal::Unread(member.clone()))?;
        let base = read(BASE).ok_or(Refusal::NoInstallation)?;
        let base = regulation::decode(base).map_err(|error| Refusal::Regulation {
            which: "the game's Game/regulation.bin",
            error,
        })?;
        let modded = regulation::decode(bytes).map_err(|error| Refusal::Regulation {
            which: "the mod's regulation.bin",
            error,
        })?;
        regulation::compatible(&base, &modded).map_err(|error| match error {
            Error::Incompatible { param, detail, .. } => Refusal::Incompatible { param, detail },
            error => Refusal::Regulation {
                which: "the mod's regulation.bin",
                error,
            },
        })?;
        let (theirs, ours) = (version(&modded), version(&base));
        if theirs != ours {
            compiled.notes.push(format!(
                "regulation.bin is regulation {theirs}, the game's is {ours}: each row the game \
                 changed between them counts as the mod's change, and merging it puts back \
                 the mod's version of the row"
            ));
        }
        let records: Vec<String> = regulation::diff(&base, &modded)
            .into_iter()
            .map(|change| change.key)
            .collect();
        if !records.is_empty() {
            compiled.merges.push(Merge {
                target: TARGET.into(),
                records,
                members: vec![member],
            });
        }
    }
    Ok(Some(compiled))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|path| (*path).to_owned()).collect()
    }

    /// Compiles `list` given the bytes of its regulation.bin and the base.
    fn compile(
        list: &[String],
        regulation: Option<&[u8]>,
        base: Option<&[u8]>,
    ) -> Result<Option<Mod>, Refusal> {
        super::compile(list, |path| match path {
            BASE => base,
            path if path.to_ascii_lowercase().ends_with("regulation.bin") => regulation,
            _ => None,
        })
    }

    #[test]
    fn the_mod_folder_is_the_first_wrapper_holding_a_game_file() {
        assert_eq!(
            mod_folder(&paths(&["parts/a.dcx", "readme.txt"])),
            Some(String::new())
        );
        assert_eq!(
            mod_folder(&paths(&["Mod/Regulation.bin"])),
            Some("Mod".into())
        );
        assert_eq!(
            mod_folder(&paths(&[
                "Game/mod/chr/c0000.anibnd.dcx",
                "Game/modengine2_launcher.exe"
            ])),
            Some("Game/mod".into())
        );
        // A DLL mod, a stray file named like a folder, a regulation deeper
        // than a mod folder: none is a mod folder.
        assert_eq!(mod_folder(&paths(&["SeamlessCoop/ersc.dll"])), None);
        assert_eq!(mod_folder(&paths(&["parts"])), None);
        assert_eq!(
            mod_folder(&paths(&["backup/regulation.bin", "readme.txt"])),
            None
        );
        // An archive named after its mod wraps it once more.
        assert_eq!(
            mod_folder(&paths(&[
                "Better Bosses/mod/regulation.bin",
                "Better Bosses/readme.txt"
            ])),
            Some("Better Bosses/mod".into())
        );
        assert_eq!(
            mod_folder(&paths(&["Better Bosses/parts/a.dcx"])),
            Some("Better Bosses".into())
        );
        // An installer's option names its own folder, however deep.
        assert_eq!(
            mod_folder(&paths(&["Options/Hard/regulation.bin"])),
            Some("Options/Hard".into())
        );
    }

    #[test]
    fn an_installer_is_left_to_umodm() {
        assert!(has_installer(&paths(&[
            "Mod/FOMod/moduleconfig.xml",
            "Mod/a/regulation.bin"
        ])));
        assert!(has_installer(&paths(&["fomod/script.cs"])));
        assert!(!has_installer(&paths(&[
            "fomod/info.xml",
            "regulation.bin"
        ])));
    }

    #[test]
    fn a_wrapped_folder_strips_its_wrapper_and_notes_what_lies_outside() {
        let list = paths(&[
            "Game/mod/parts/am_m_1000.partsbnd.dcx",
            "Game/modengine2/bin/modengine2.dll",
            "Game/modengine2/bin/lua.dll",
            "Game/modengine2_launcher.exe",
            "readme.txt",
        ]);
        let compiled = compile(&list, None, None).unwrap().unwrap();
        assert_eq!(compiled.files, ["Game/mod/parts/am_m_1000.partsbnd.dcx"]);
        assert_eq!(compiled.strip, ["Game/mod"]);
        assert_eq!(
            compiled.notes,
            [
                "left out Game/modengine2/ (2 files): it lies outside the mod folder Game/mod/, the only one ModEngine2 reads",
                "left out Game/modengine2_launcher.exe: it lies outside the mod folder Game/mod/, the only one ModEngine2 reads",
                "left out readme.txt: it lies outside the mod folder Game/mod/, the only one ModEngine2 reads",
            ]
        );
        assert!(compiled.merges.is_empty());
    }

    #[test]
    fn the_regulation_merges_the_rows_it_changes() {
        let base = fixture::base_bytes();
        let modded = fixture::format_mod_bytes();
        let list = paths(&["mod/parts/a.dcx", "mod/regulation.bin"]);
        let compiled = compile(&list, Some(&modded), Some(&base)).unwrap().unwrap();
        assert_eq!(
            compiled.merges,
            [Merge {
                target: TARGET.into(),
                records: vec!["EquipParamWeapon:2000".into(), "SpEffectParam:20#1".into()],
                members: vec!["mod/regulation.bin".into()],
            }]
        );
        assert!(compiled.notes.is_empty(), "{:?}", compiled.notes);
        // The base itself changes nothing: a member, no merge.
        let same = compile(&list, Some(&base), Some(&base)).unwrap().unwrap();
        assert!(same.merges.is_empty());
        assert_eq!(same.files, list);
    }

    #[test]
    fn a_regulation_without_the_installation_is_refused() {
        let modded = fixture::format_mod_bytes();
        let list = paths(&["regulation.bin"]);
        assert_eq!(
            compile(&list, Some(&modded), None),
            Err(Refusal::NoInstallation)
        );
        // Files without a regulation need no installation.
        assert!(
            compile(&paths(&["msg/engus/a.msgbnd.dcx"]), None, None)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn a_regulation_for_another_game_version_is_refused_or_noted() {
        let base = fixture::base();
        let mut wider = base.clone();
        for row in &mut wider.param_mut("EquipParamWeapon").unwrap().rows {
            row.data.push(0);
        }
        let list = paths(&["regulation.bin"]);
        let refusal = compile(
            &list,
            Some(&regulation::encode(&wider).unwrap()),
            Some(&regulation::encode(&base).unwrap()),
        )
        .unwrap_err();
        assert!(
            matches!(&refusal, Refusal::Incompatible { param, .. } if param == "EquipParamWeapon"),
            "{refusal}"
        );

        let mut older = base.clone();
        older.header.version = *b"11210000";
        let compiled = compile(
            &list,
            Some(&regulation::encode(&older).unwrap()),
            Some(&regulation::encode(&base).unwrap()),
        )
        .unwrap()
        .unwrap();
        assert_eq!(compiled.notes.len(), 1);
        assert!(
            compiled.notes[0].contains("regulation 11210000"),
            "{}",
            compiled.notes[0]
        );
    }

    #[test]
    fn garbage_is_refused_with_its_name() {
        let base = fixture::base_bytes();
        let refusal = compile(
            &paths(&["regulation.bin"]),
            Some(b"not a regulation"),
            Some(&base),
        )
        .unwrap_err();
        assert!(
            refusal
                .to_string()
                .starts_with("the mod's regulation.bin does not read"),
            "{refusal}"
        );
    }
}
