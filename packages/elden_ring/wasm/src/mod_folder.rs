//! The `mod` format: the mods of Elden Ring as Mod Engine 3 loads them from
//! `Game/mod/`.
//!
//! **What says how a mod loads.** A profile, when the mod ships one ([`profile`]):
//! its folders, its DLLs, their order and how each loads, and the options it sets
//! for the game. Of several, the one that names the least the mod lacks, then the
//! one nearest the artifact's top; when that leaves several that differ, the user
//! picks.
//!
//! Else the artifact's own shape. Mod Engine 3 serves a game file from a folder that
//! holds it at the path the game's archives give it: its asset folders (`parts/`,
//! `chr/`, `msg/`, ...) and `regulation.bin`
//! (https://me3.help/en/latest/user-guide/creating-mod-profiles/). The mod folder is
//! the first of the artifact's root, `mod/` and `Game/mod/` (the wrappers mod
//! archives use), then the same under the artifact's one top folder when every file
//! lies in one (an archive named after its mod, `Mod Name/mod/...`), and in that
//! one's, and so on, that holds `regulation.bin` or a file inside one of the game's
//! top-level asset folders, the folders of Elden Ring's archives as UXM's file list
//! names them, `sd/` being its sound archive
//! (https://github.com/Nordgaren/UXM-Selective-Unpack/blob/master/UXM/res/EldenRingDictionary.txt).
//!
//! An artifact without either, such as a DLL mod, is laid out by umodm: this format
//! only says which of its DLLs load otherwise than Mod Engine 3 does by itself
//! ([`crate::dll`]). Nor is one with a FOMOD installer, or with several mod folders to
//! pick from, its own: umodm reads those, and asks this format which rows each
//! option's files merge.
//!
//! **What it compiles.** Every file of the mod folder is a member; a wrapper folder is
//! the mod's `strip`, so a member lands in `Game/mod/` as it would from the folder
//! itself. With a profile, each file has the place it goes to: the folders it serves
//! are laid over one another in `Game/mod/`, and a DLL outside them goes there in the
//! folder it lies in, with all that folder holds. What lies elsewhere, such as a bundled
//! copy of a mod loader or a readme, is left out with a note. The `regulation.bin` the
//! game gets is also a merge into `Game/mod/regulation.bin`: its records are the param
//! rows it adds, changes or removes against the installation's `Game/regulation.bin`,
//! named `<Param>:<id>` (`#<n>` for the n-th further row of one id), so two mods
//! changing different rows both apply, and of two changing one row the later in the
//! regulation plane's order wins it.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::Serialize;

use crate::profile::{self, EARLY, Profile, file_name, folder, is_profile};
use crate::regulation::{self, Error, Regulation};

/// The installation's regulation, the format's input.
pub const BASE: &str = "game:Game/regulation.bin";
/// The folder Mod Engine 3 serves to the game.
const MOD: &str = "game:Game/mod";
/// The file the merges write: that folder's regulation.
pub const TARGET: &str = "game:Game/mod/regulation.bin";
/// The profile umodm has Mod Engine 3 start the game with.
const OWN_PROFILE: &str = "game:Game/me3/umodm.me3";
/// The field that says how Mod Engine 3 loads a DLL: what goes after its path in
/// the profile, or 0 for one it does not load.
const NATIVE: &str = "Native";
/// What umodm puts the mod's name in the place of.
const FOLDER: &str = "{folder}";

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
    /// The files it always installs.
    pub files: Vec<File>,
    /// The wrapper folder the mod folder sits in, when it has one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub strip: Vec<String>,
    /// What the format left out.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// How Mod Engine 3 loads its DLLs, where that is not as any other.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, BTreeMap<&'static str, How>>,
    /// Which of its profiles to follow, when it ships several.
    #[serde(rename = "choice", skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// What each of them installs.
    #[serde(rename = "option", skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ModOption>,
    /// The regulation's rows, when it changes any.
    #[serde(rename = "merge", skip_serializing_if = "Vec::is_empty")]
    pub merges: Vec<Merge>,
    /// The options its profile sets for the game.
    #[serde(rename = "setting", skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<Setting>,
}

/// A file of the mod: where it goes is said, or follows from its path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum File {
    Member(String),
    To { file: String, to: String },
}

impl File {
    fn member(&self) -> &str {
        match self {
            Self::Member(file) | Self::To { file, .. } => file,
        }
    }
}

/// How Mod Engine 3 loads a DLL ([`NATIVE`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum How {
    Not(u8),
    With(String),
}

/// A `[[mod.choice]]` without a default: only the user knows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub id: &'static str,
    pub name: &'static str,
    pub values: Vec<ChoiceValue>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChoiceValue {
    pub id: String,
    pub name: String,
}

/// The terms that pick an option or a setting (SPEC §5).
type When = Vec<BTreeMap<&'static str, Vec<String>>>;

/// A `[[mod.option]]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModOption {
    pub id: String,
    pub when: When,
    pub files: Vec<File>,
}

/// A `[[mod.setting]]`: what a mod's profile sets in umodm's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Setting {
    pub member: String,
    pub target: &'static str,
    pub expr: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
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

impl Profile {
    /// Whether one of its folders holds `path`.
    fn serves(&self, path: &str) -> bool {
        let mut packages = self.packages.iter();
        packages.any(|package| under(path, package).is_some())
    }
}

/// Whether a path under a mod folder is one Mod Engine 3 serves to the game.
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

/// A mod loader some archives bundle, which umodm installs once for every mod.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Loader {
    Two,
    Three,
}

/// The mod loader the file at `path` is a part of, if any.
fn loader_of(path: &str) -> Option<Loader> {
    let name = file_name(path).to_ascii_lowercase();
    let launches = |start: &str| name.starts_with(start) && name.contains('.');
    // Its settings for other games, and what it wrote on the author's machine.
    let others = ["config_armoredcore6.toml", "config_darksouls3.toml"].contains(&name.as_str())
        || name.starts_with("modengine_") && name.ends_with(".log");
    if path
        .split('/')
        .any(|part| part.eq_ignore_ascii_case("modengine2"))
        || name == "modengine2_launcher.exe"
        || launches("launchmod_")
        || others
    {
        Some(Loader::Two)
    } else if ["me3", "me3.exe", "me3-launcher.exe", "me3_mod_host.dll"].contains(&name.as_str())
        || launches("launch-") && name.contains("-mods.")
    {
        Some(Loader::Three)
    } else {
        None
    }
}

/// What to say of the mod loaders `paths` bundle.
fn bundled(paths: &[String]) -> impl Iterator<Item = String> {
    let has = |loader| paths.iter().any(|path| loader_of(path) == Some(loader));
    let two = has(Loader::Two).then_some(
        "it bundles Mod Engine 2, which is not installed: umodm installs Mod Engine 3, which does \
         its work",
    );
    let three = has(Loader::Three)
        .then_some("it bundles Mod Engine 3, which is not installed: umodm installs its own");
    two.into_iter().chain(three).map(str::to_owned)
}

/// The DLLs among `paths` that are a mod's.
pub fn dlls(paths: &[String]) -> impl Iterator<Item = &str> {
    let paths = paths.iter().map(String::as_str);
    paths.filter(|path| path.to_ascii_lowercase().ends_with(".dll") && loader_of(path).is_none())
}

/// Compiles an artifact: `paths`, every file; `read`, the bytes of a file
/// by its path, the artifact's or [`BASE`], the installation's regulation,
/// when given; `extensions`, the DLLs made for Mod Engine 2. `None` when there is
/// nothing to say of the artifact. One without files is laid out by umodm.
pub fn compile<'a>(
    paths: &[String],
    read: impl Fn(&str) -> Option<&'a [u8]>,
    extensions: &HashSet<&str>,
) -> Result<Option<Mod>, Refusal> {
    // In path order, whatever order the artifact lists them in.
    let mut sorted = paths.to_vec();
    sorted.sort_unstable();
    let Found {
        profiles,
        beside,
        notes,
    } = profiles(&sorted, &read);
    let mut compiled = match &profiles[..] {
        [] => by_folder(&sorted, &read, beside)?,
        [one] => by_profile(&sorted, &read, one)?,
        several => by_choice(&sorted, &read, several)?,
    };
    compiled.notes.extend(notes);

    let installed: Vec<&File> = compiled
        .files
        .iter()
        .chain(compiled.options.iter().flat_map(|option| &option.files))
        .collect();
    let installed: HashSet<&str> = installed.into_iter().map(File::member).collect();
    let mut told = Vec::new();
    for path in &sorted {
        // One umodm lays out has all of its files.
        let here = installed.is_empty() || installed.contains(path.as_str());
        if !here || compiled.metadata.contains_key(path) || loader_of(path).is_some() {
            continue;
        }
        if extensions.contains(path.as_str()) {
            told.push((path, EARLY));
        } else if path.to_ascii_lowercase().ends_with(".asi") {
            // A DLL by another name.
            told.push((path, ""));
        }
    }
    for (path, how) in told {
        compiled.metadata.insert(path.clone(), native(how));
    }
    Ok((compiled != Mod::default()).then_some(compiled))
}

/// The [`NATIVE`] of a DLL that Mod Engine 3 loads as `how` says.
fn native(how: &str) -> BTreeMap<&'static str, How> {
    BTreeMap::from([(NATIVE, How::With(how.to_owned()))])
}

/// The profiles of an artifact.
#[derive(Default)]
struct Found {
    /// Those to follow; the user picks among several.
    profiles: Vec<Profile>,
    /// One that names nothing the artifact has, though the options it sets are the
    /// mod's.
    beside: Option<Profile>,
    /// What to say of the others.
    notes: Vec<String>,
}

/// Finds among the artifact's `paths` the profiles to follow.
fn profiles<'a>(paths: &[String], read: &impl Fn(&str) -> Option<&'a [u8]>) -> Found {
    let mut found = Found::default();
    let mut usable: Vec<Profile> = Vec::new();
    for path in paths.iter().filter(|path| is_profile(path)) {
        let Some(bytes) = read(path) else {
            continue;
        };
        match profile::read(path, bytes, paths) {
            Ok(None) => {}
            Ok(Some(own)) if own.packages.is_empty() && own.natives.is_empty() => {
                found.beside.get_or_insert(own);
            }
            Ok(Some(own)) => usable.push(own),
            Err(why) => found.notes.push(format!("{path} cannot be read: {why}")),
        }
    }
    // One made for the loader that loads the mod says more than one for another.
    let is_me3 = |own: &Profile| own.path.to_ascii_lowercase().ends_with(".me3");
    if usable.iter().any(is_me3) {
        usable.retain(is_me3);
    }
    let rank = |own: &Profile| (own.missing.len(), own.path.matches('/').count());
    let Some(best) = usable.iter().map(rank).min() else {
        return found;
    };
    for own in usable {
        let same = |other: &Profile| {
            (&other.packages, &other.natives, &other.settings)
                == (&own.packages, &own.natives, &own.settings)
        };
        if rank(&own) > best {
            found.notes.push(if own.missing.is_empty() {
                format!("{} is not followed: the mod has another profile", own.path)
            } else {
                let missing = own.missing.join(", ");
                format!(
                    "{} is not followed: it loads {missing}, which the mod does not ship. To have \
                     both, add that mod too",
                    own.path
                )
            });
        } else if !found.profiles.iter().any(same) {
            found.profiles.push(own);
        }
    }
    found
}

/// The mod without a profile: its mod folder, when it has one. `beside` is a
/// profile that names nothing in it.
fn by_folder<'a>(
    paths: &[String],
    read: &impl Fn(&str) -> Option<&'a [u8]>,
    beside: Option<Profile>,
) -> Result<Mod, Refusal> {
    let mut compiled = Mod::default();
    if let Some(beside) = beside {
        compiled.settings.extend(setting(&beside, None));
        compiled.notes.extend(beside.notes);
    }
    let Some(root) = mod_folder(paths) else {
        return Ok(compiled);
    };
    if !root.is_empty() {
        compiled.strip.push(root.clone());
    }
    let (inside, outside): (Vec<&String>, Vec<&String>) = paths
        .iter()
        .filter(|path| !is_profile(path))
        .partition(|path| under(path, &root).is_some());
    let regulation = inside.iter().find(|path| {
        under(path, &root).is_some_and(|rel| rel.eq_ignore_ascii_case("regulation.bin"))
    });
    compiled.notes.extend(bundled(paths));
    compiled.notes.extend(left_out(&outside, &root, |part| {
        let shown = if root.is_empty() { "" } else { "/" };
        format!("left out {part}: it lies outside the mod folder {root}{shown}")
    }));
    if let Some(member) = regulation {
        merge(member, read, &mut compiled)?;
    }
    compiled.files = inside.into_iter().cloned().map(File::Member).collect();
    Ok(compiled)
}

/// What to say of the files `outside` the folder `root`, those of one folder
/// together, a mod loader's aside: `say` says it of a part.
fn left_out(outside: &[&String], root: &str, say: impl Fn(&str) -> String) -> Vec<String> {
    let mut parts: Vec<(&str, usize)> = Vec::new();
    for path in outside.iter().filter(|path| loader_of(path).is_none()) {
        let part = outside_part(path, root);
        match parts.iter_mut().find(|(known, _)| *known == part) {
            Some((_, count)) => *count += 1,
            None => parts.push((part, 1)),
        }
    }
    let shown = parts.into_iter().map(|(part, count)| {
        if part.ends_with('/') {
            format!("{part} ({count} file{})", if count == 1 { "" } else { "s" })
        } else {
            part.to_owned()
        }
    });
    shown.map(|part| say(&part)).collect()
}

/// The mod its one profile describes.
fn by_profile<'a>(
    paths: &[String],
    read: &impl Fn(&str) -> Option<&'a [u8]>,
    profile: &Profile,
) -> Result<Mod, Refusal> {
    let placed = place(paths, profile);
    let mut compiled = Mod {
        metadata: natives(&placed, &[profile]),
        settings: setting(profile, None).into_iter().collect(),
        notes: bundled(paths).chain(said(profile)).collect(),
        ..Mod::default()
    };
    if let Some(member) = placed.regulation() {
        if !profile.serves(member) {
            compiled.notes.push(format!(
                "{member} goes in too: the folders of {} have none",
                file_name(&profile.path)
            ));
        }
        merge(member, read, &mut compiled)?;
    }
    let taken: HashSet<&str> = placed.files.iter().map(|(file, _)| *file).collect();
    let rest: Vec<&String> = paths
        .iter()
        // One that a later folder of the profile overrides is not left out.
        .filter(|path| !is_profile(path) && !profile.serves(path) && !taken.contains(path.as_str()))
        .collect();
    let name = file_name(&profile.path);
    compiled
        .notes
        .extend(left_out(&rest, folder(&profile.path), |part| {
            format!("left out {part}: {name} does not use it")
        }));
    compiled.files = placed.into_files();
    Ok(compiled)
}

/// The mod of which each of `profiles` describes one version.
fn by_choice<'a>(
    paths: &[String],
    read: &impl Fn(&str) -> Option<&'a [u8]>,
    profiles: &[Profile],
) -> Result<Mod, Refusal> {
    const PICKED: &str = "profile";
    let mut compiled = Mod {
        notes: bundled(paths).collect(),
        ..Mod::default()
    };
    let mut values: Vec<ChoiceValue> = Vec::new();
    let every: Vec<&Profile> = profiles.iter().collect();
    for profile in profiles {
        let name = file_name(&profile.path);
        let name = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        let mut id = slug(name);
        while values.iter().any(|value| value.id == id) {
            id.push_str("-2");
        }
        let when: When = vec![BTreeMap::from([(PICKED, vec![id.clone()])])];
        let mut placed = place(paths, profile);
        // What only another of the profiles uses stays out of this one.
        let uses = |own: &Profile, file: &str| {
            own.natives.iter().any(|native| native.path == file) || own.serves(file)
        };
        placed.files.retain(|(file, _)| {
            uses(profile, file) || !profiles.iter().any(|other| uses(other, file))
        });
        compiled.metadata.extend(natives(&placed, &every));
        if let Some(member) = placed.regulation() {
            let known = compiled
                .merges
                .iter()
                .any(|merge| merge.members.iter().any(|own| own == member));
            if !known {
                merge(member, read, &mut compiled)?;
            }
        }
        let own = said(profile).map(|note| format!("with the profile {name}: {note}"));
        compiled.notes.extend(own);
        compiled
            .settings
            .extend(setting(profile, Some(when.clone())));
        compiled.options.push(ModOption {
            id: id.clone(),
            when,
            files: placed.into_files(),
        });
        values.push(ChoiceValue {
            id,
            name: name.to_owned(),
        });
    }
    compiled.choices.push(Choice {
        id: PICKED,
        name: "Version to play",
        values,
    });
    Ok(compiled)
}

/// `name` as an id: its letters and digits, in lowercase.
fn slug(name: &str) -> String {
    let words = name.split(|c: char| !c.is_alphanumeric());
    let words: Vec<String> = words
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        "profile".into()
    } else {
        words.join("-")
    }
}

/// What to say of `profile`, which umodm follows.
fn said(profile: &Profile) -> impl Iterator<Item = String> {
    let missing = (!profile.missing.is_empty()).then(|| {
        format!(
            "{} loads {}, which the mod does not ship: add that mod too",
            file_name(&profile.path),
            profile.missing.join(", ")
        )
    });
    profile.notes.iter().cloned().chain(missing)
}

/// What `profile` sets for the game.
fn setting(profile: &Profile, when: Option<When>) -> Option<Setting> {
    (!profile.settings.is_empty()).then(|| Setting {
        member: profile.path.clone(),
        target: OWN_PROFILE,
        expr: profile.settings.join("\n"),
        when,
    })
}

/// Where the files a profile uses go: each with its target, the DLLs it loads
/// first, in its order.
struct Placed<'p> {
    files: Vec<(&'p str, String)>,
}

impl Placed<'_> {
    /// The regulation the game gets.
    fn regulation(&self) -> Option<&str> {
        let mut files = self.files.iter();
        files
            .find(|(_, to)| to.eq_ignore_ascii_case(TARGET))
            .map(|(file, _)| *file)
    }

    fn into_files(self) -> Vec<File> {
        let to = |(file, to): (&str, String)| File::To {
            file: file.to_owned(),
            to,
        };
        self.files.into_iter().map(to).collect()
    }
}

/// Lays the folders of `profile` over one another in the mod folder, and the
/// folder of each DLL outside them beside.
fn place<'p>(paths: &'p [String], profile: &Profile) -> Placed<'p> {
    let paths = || {
        let own = |path: &&String| !is_profile(path) && loader_of(path).is_none();
        paths.iter().filter(own).map(String::as_str)
    };
    // What each path in the mod folder holds, and where each file went.
    let mut held: BTreeMap<String, (&str, String)> = BTreeMap::new();
    let mut went: BTreeMap<&str, String> = BTreeMap::new();
    let mut put = |path: &'p str, rel: String| {
        let key = rel.to_ascii_lowercase();
        went.insert(path, key.clone());
        held.insert(key, (path, format!("{MOD}/{rel}")));
    };
    for package in &profile.packages {
        for path in paths() {
            if let Some(rel) = under(path, package) {
                put(path, rel.to_owned());
            }
        }
    }
    // An outer folder holds those in it.
    let natives = profile.natives.iter().map(|native| native.path.as_str());
    let folders: BTreeSet<(usize, &str)> = natives
        .filter(|path| !profile.serves(path))
        .map(|path| (folder(path).len(), folder(path)))
        .collect();
    let mut taken: Vec<&str> = Vec::new();
    for (_, own) in folders {
        if taken
            .iter()
            .any(|outer| own == *outer || under(own, outer).is_some())
        {
            continue;
        }
        taken.push(own);
        // The mod's name at the artifact's top, as for any other DLL mod.
        let name = match file_name(own) {
            "" => FOLDER,
            name => name,
        };
        for path in paths().filter(|path| !profile.serves(path)) {
            if let Some(rel) = under(path, own) {
                put(path, format!("{name}/{rel}"));
            }
        }
    }
    // Whose folders lack a regulation, and which has one beside or above it, asks the
    // player to copy it there.
    if !held.contains_key("regulation.bin") {
        let above = paths().filter(|path| {
            file_name(path).eq_ignore_ascii_case("regulation.bin")
                && (folder(path).is_empty() || under(&profile.path, folder(path)).is_some())
        });
        if let Some(path) = above.max_by_key(|path| path.len()) {
            held.insert("regulation.bin".into(), (path, TARGET.into()));
        }
    }
    let mut files = Vec::with_capacity(held.len());
    for native in &profile.natives {
        let key = went.get(native.path.as_str());
        files.extend(key.and_then(|key| held.remove(key)));
    }
    files.extend(held.into_values());
    Placed { files }
}

/// How Mod Engine 3 loads the DLLs among `placed`, as `profiles` say: when they
/// name any, it loads no other.
fn natives(
    placed: &Placed<'_>,
    profiles: &[&Profile],
) -> BTreeMap<String, BTreeMap<&'static str, How>> {
    let named = || profiles.iter().flat_map(|profile| &profile.natives);
    if named().next().is_none() {
        return BTreeMap::new();
    }
    let is_dll = |file: &str| {
        let file = file.to_ascii_lowercase();
        file.ends_with(".dll") || file.ends_with(".asi")
    };
    let files = placed.files.iter().map(|(file, _)| *file);
    files
        .filter_map(|file| {
            let own = named().find(|native| native.path == file);
            let how = match own {
                Some(own) => native(&own.how),
                None if is_dll(file) => BTreeMap::from([(NATIVE, How::Not(0))]),
                None => return None,
            };
            Some((file.to_owned(), how))
        })
        .collect()
}

/// Adds to `compiled` the rows that `member`, a regulation.bin, changes against
/// the installation's.
fn merge<'a>(
    member: &str,
    read: &impl Fn(&str) -> Option<&'a [u8]>,
    compiled: &mut Mod,
) -> Result<(), Refusal> {
    let bytes = read(member).ok_or_else(|| Refusal::Unread(member.to_owned()))?;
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
            members: vec![member.to_owned()],
        });
    }
    Ok(())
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
        compile_with(list, &[], |path| match path {
            BASE => base,
            path if path.to_ascii_lowercase().ends_with("regulation.bin") => regulation,
            _ => None,
        })
    }

    /// Compiles `list`, of which `extensions` are DLLs made for Mod Engine 2.
    fn compile_with<'a>(
        list: &[String],
        extensions: &[&str],
        read: impl Fn(&str) -> Option<&'a [u8]>,
    ) -> Result<Option<Mod>, Refusal> {
        super::compile(list, read, &extensions.iter().copied().collect())
    }

    /// Compiles `list`, whose profiles are `profiles`, for a mod without a
    /// regulation.bin.
    fn with_profiles(list: &[&str], profiles: &[(&str, &str)]) -> Mod {
        let read = |path: &str| {
            let mut profiles = profiles.iter();
            let own = profiles.find(|(own, _)| *own == path);
            own.map(|(_, text)| text.as_bytes())
        };
        compile_with(&paths(list), &[], read).unwrap().unwrap()
    }

    fn members(list: &[&str]) -> Vec<File> {
        list.iter()
            .map(|path| File::Member((*path).into()))
            .collect()
    }

    /// Each of `files` with where it goes, relative to `Game/mod`.
    fn placed(files: &[File]) -> Vec<String> {
        let to = |file: &File| match file {
            File::Member(file) => format!("{file} goes by its path"),
            File::To { file, to } => {
                let to = to.strip_prefix("game:Game/mod/").unwrap();
                format!("{file} > {to}")
            }
        };
        files.iter().map(to).collect()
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
        assert_eq!(
            compiled.files,
            members(&["Game/mod/parts/am_m_1000.partsbnd.dcx"])
        );
        assert_eq!(compiled.strip, ["Game/mod"]);
        assert_eq!(
            compiled.notes,
            [
                "it bundles Mod Engine 2, which is not installed: umodm installs Mod Engine 3, which does its work",
                "left out readme.txt: it lies outside the mod folder Game/mod/",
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
        assert_eq!(
            same.files,
            members(&["mod/parts/a.dcx", "mod/regulation.bin"])
        );
    }

    /// The shape most big mods have: their folder, the DLLs in it, and a DLL one of
    /// those loads by itself.
    #[test]
    fn a_profile_says_which_dlls_load_and_in_which_order() {
        let compiled = with_profiles(
            &[
                "Big/big.me3",
                "Big/start.bat",
                "Big/mod/dll/helper.dll",
                "Big/mod/dll/a.dll",
                "Big/mod/dll/a.ini",
                "Big/mod/dll/b.dll",
                "Big/mod/parts/x.partsbnd.dcx",
                "Big/bin/me3.exe",
            ],
            &[(
                "Big/big.me3",
                r#"
profileVersion = "v1"
savefile = "BIG.sl2"
packages = [{ path = "mod" }]
natives = [{ path = "mod/dll/b.dll" }, { path = "mod/dll/a.dll", load_early = true }]
"#,
            )],
        );
        assert_eq!(
            placed(&compiled.files),
            [
                "Big/mod/dll/a.dll > dll/a.dll",
                "Big/mod/dll/b.dll > dll/b.dll",
                "Big/mod/dll/a.ini > dll/a.ini",
                "Big/mod/dll/helper.dll > dll/helper.dll",
                "Big/mod/parts/x.partsbnd.dcx > parts/x.partsbnd.dcx",
            ]
        );
        let how = |file: &str| compiled.metadata[file][NATIVE].clone();
        assert_eq!(how("Big/mod/dll/a.dll"), How::With(EARLY.into()));
        assert_eq!(how("Big/mod/dll/b.dll"), How::With(String::new()));
        assert_eq!(how("Big/mod/dll/helper.dll"), How::Not(0));
        assert_eq!(
            compiled.settings,
            [Setting {
                member: "Big/big.me3".into(),
                target: OWN_PROFILE,
                expr: "savefile = \"BIG.sl2\"".into(),
                when: None,
            }]
        );
        assert_eq!(
            compiled.notes[..2],
            [
                "it bundles Mod Engine 3, which is not installed: umodm installs its own",
                "it plays on a save of its own, BIG.sl2: Mod Engine 3 copies yours into it the first time, and yours stays as it is",
            ]
        );
        assert_eq!(
            compiled.notes[2],
            "left out Big/start.bat: big.me3 does not use it"
        );
    }

    /// The later folder wins in a `.me3`, the first in Mod Engine 2's settings; a
    /// DLL outside them keeps the folder it lies in, with what it reads there.
    #[test]
    fn the_folders_of_a_profile_are_laid_over_one_another() {
        let list = [
            "config_eldenring.toml",
            "base/msg/a",
            "base/parts/x",
            "ui/msg/a",
            "natives/Tool/tool.dll",
            "natives/Tool/data/tool.bin",
            "natives/readme.md",
        ];
        let compiled = with_profiles(
            &list,
            &[(
                "config_eldenring.toml",
                r#"
[modengine]
external_dlls = ["natives\\Tool\\tool.dll"]
[extension.mod_loader]
mods = [{ name = "ui", path = "ui" }, { name = "base", path = "base" }]
"#,
            )],
        );
        assert_eq!(
            placed(&compiled.files),
            [
                "natives/Tool/tool.dll > Tool/tool.dll",
                "ui/msg/a > msg/a",
                "base/parts/x > parts/x",
                "natives/Tool/data/tool.bin > Tool/data/tool.bin",
            ]
        );
    }

    /// A DLL at the archive's top goes to a folder named after its mod, as when no
    /// profile comes with it: its settings stay where the player has them.
    /// Its author tells the player to copy it in the folder: Ascended Mod.
    #[test]
    fn a_regulation_above_the_folders_of_a_profile_goes_in_too() {
        let config =
            "[extension.mod_loader]\nmods = [{ enabled = true, name = 'a', path = 'mod' }]\n";
        let list = [
            "Big/regulation.bin",
            "Big/ModEngine/config_darksouls3.toml",
            "Big/ModEngine/config_eldenring.toml",
            "Big/ModEngine/mod/parts/a.dcx",
            "Big/ModEngine/modengine_2022-04-02.log",
            "Big/optional/regulation.bin",
        ];
        let (base, regulation) = (fixture::base_bytes(), fixture::format_mod_bytes());
        let read = compile_with(&paths(&list), &[], |path| match path {
            BASE => Some(&base),
            "Big/regulation.bin" => Some(&regulation),
            "Big/ModEngine/config_eldenring.toml" => Some(config.as_bytes()),
            _ => None,
        });
        let read = read.unwrap().unwrap();
        assert_eq!(
            placed(&read.files),
            [
                "Big/ModEngine/mod/parts/a.dcx > parts/a.dcx",
                "Big/regulation.bin > regulation.bin",
            ]
        );
        assert_eq!(read.merges[0].members, ["Big/regulation.bin"]);
        assert_eq!(
            read.notes,
            [
                "it bundles Mod Engine 2, which is not installed: umodm installs Mod Engine 3, which does its work",
                "Big/regulation.bin goes in too: the folders of config_eldenring.toml have none",
                "left out Big/optional/ (1 file): config_eldenring.toml does not use it",
            ]
        );
    }

    #[test]
    fn a_dll_mod_with_a_profile_goes_where_it_went_without() {
        let compiled = with_profiles(
            &["merchant.dll", "merchant.ini", "merchant.me3"],
            &[(
                "merchant.me3",
                "profileVersion = 'v1'\n[[natives]]\npath = 'merchant.dll'\n",
            )],
        );
        assert_eq!(
            placed(&compiled.files),
            [
                "merchant.dll > {folder}/merchant.dll",
                "merchant.ini > {folder}/merchant.ini",
            ]
        );
    }

    /// The Convergence ships one for Seamless Co-op too, which it does not hold.
    #[test]
    fn of_two_profiles_the_one_that_lacks_nothing_is_followed() {
        let text = |more: &str| {
            format!("profileVersion = 'v1'\npackages = [{{ path = 'mod' }}]\nnatives = [{more}]\n")
        };
        let (alone, both) = (text(""), text("{ path = 'SeamlessCoop/ersc.dll' }"));
        let compiled = with_profiles(
            &["a coop.me3", "big.me3", "mod/parts/x"],
            &[("a coop.me3", &both), ("big.me3", &alone)],
        );
        assert!(compiled.choices.is_empty());
        assert_eq!(placed(&compiled.files), ["mod/parts/x > parts/x"]);
        assert_eq!(
            compiled.notes,
            [
                "a coop.me3 is not followed: it loads SeamlessCoop/ersc.dll, which the mod does not ship. To have both, add that mod too"
            ]
        );
    }

    #[test]
    fn the_user_picks_among_profiles_that_differ() {
        let text = |name: &str| {
            format!(
                "profileVersion = 'v1'\nsavefile = '{name}.sl2'\npackages = [{{ path = '{name}' }}]\nnatives = [{{ path = '{name}.dll' }}]\n"
            )
        };
        let (easy, hard) = (text("easy"), text("hard"));
        let compiled = with_profiles(
            &[
                "Easy.me3",
                "Hard.me3",
                "easy.dll",
                "hard.dll",
                "easy/msg/a",
                "hard/msg/a",
            ],
            &[("Easy.me3", &easy), ("Hard.me3", &hard)],
        );
        assert!(compiled.files.is_empty());
        let values: Vec<(&str, &str)> = compiled.choices[0]
            .values
            .iter()
            .map(|value| (value.id.as_str(), value.name.as_str()))
            .collect();
        assert_eq!(values, [("easy", "Easy"), ("hard", "Hard")]);
        let hard = &compiled.options[1];
        assert_eq!(
            hard.when,
            [BTreeMap::from([("profile", vec!["hard".to_owned()])])]
        );
        assert_eq!(
            placed(&hard.files),
            ["hard.dll > {folder}/hard.dll", "hard/msg/a > msg/a"]
        );
        assert_eq!(compiled.settings[1].when.as_ref(), Some(&hard.when));
    }

    /// umodm lays such a mod out: the format says only how its DLLs load.
    #[test]
    fn a_dll_mod_without_a_profile_has_no_files_here() {
        let list = paths(&["SeamlessCoop/ersc.dll", "SeamlessCoop/ersc_settings.ini"]);
        let told = compile_with(&list, &["SeamlessCoop/ersc.dll"], |_| None);
        let told = told.unwrap().unwrap();
        assert!(told.files.is_empty());
        assert_eq!(
            told.metadata["SeamlessCoop/ersc.dll"][NATIVE],
            How::With(EARLY.into())
        );
        assert_eq!(compile_with(&list, &[], |_| None), Ok(None));
    }

    #[test]
    fn a_profile_that_cannot_be_read_is_told() {
        let compiled = with_profiles(
            &["x.me3", "parts/a"],
            &[("x.me3", "profileVersion = 'v9'\n")],
        );
        assert_eq!(compiled.files, members(&["parts/a"]));
        assert_eq!(
            compiled.notes,
            ["x.me3 cannot be read: it is a profile of version v9"]
        );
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
