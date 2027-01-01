//! The `seventh_heaven` format: a 7th Heaven mod, its files and `mod.xml`,
//! compiled to the Mod JSON umodm reads (SPEC §12 `[[mod]]`).
//!
//! 7th Heaven serves a mod's files from the folders its options switch on:
//! each `<Conditional>`, then each `<ModFolder>`, in manifest order, the
//! first that holds a file winning (`AppWrapper/Wrap.cs`, `VFile.MapFile`);
//! from the archive's root only while no folder is on; and it applies every
//! file under the root's `hext/` whatever the options say. Here each declared
//! folder becomes an option selected by the choices that switch it on, in
//! that order, and `strip` takes the folder off its files' paths.
//!
//! Every Hext file applies, in the order 7th Heaven applies them: the game
//! file numbers them in member order, and the format orders them by making
//! each folder's Hext files options of their own ([`hext_options`]).
//!
//! `<FFNxConfig>` becomes patches of `FFNx.toml`, held by `mod.xml`, each
//! applying under the choices its attributes name.
//!
//! The mod provides its `<ID>` at its `<Version>` ([`relations`]), so the
//! mods that name it in `<Compatibility>` or `<OrderConstraints>` find it:
//! a `<Require>` becomes `depends`, a `<Forbid>` `conflicts`, and an order
//! constraint `load_before` or `load_after`.
//!
//! A folder that waits on the running game, or on anything else that is not
//! the player's choices, is left out. `notes` has what the player must know of that,
//! or can do something about, once for all it is true of; an author's slip that
//! changes nothing for the player has none.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::manifest::{
    self, CompatEntry, Condition, ConfigOption, FfnxSetting, FfnxValue, Folder, Manifest,
};
use crate::when::{self, Comparison, Expr, Op, Term};

/// What `<FFNxConfig>` patches.
const FFNX_TOML: &str = "game:FFNx.toml";

/// The Mod JSON this format returns.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Mod {
    /// The mod's id: `<Name>` as a slug, or empty for the host to fill.
    pub id: String,
    /// `<Name>`, or empty for the host to fill.
    pub name: String,
    /// The files every profile gets.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// The declared folders, which placement takes off a member's path.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub strip: Vec<String>,
    /// `<Version>`, as its author wrote it: `provides` has it as it compares.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Its `<ID>` at its `<Version>`, for other mods to name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<String>,
    /// The mods each `<Require>` names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depends: Vec<String>,
    /// The mods each `<Forbid>` names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
    /// The mods it sits above in 7th Heaven's list, which it wins over.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub load_after: Vec<String>,
    /// The mods it sits below in 7th Heaven's list, which win over it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub load_before: Vec<String>,
    /// What the manifest calls the mods of `depends`, by GUID.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub titles: BTreeMap<String, String>,
    /// One choice per `<ConfigOption>`.
    #[serde(rename = "choice", skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// One option per declared folder that can be on, then one per Hext
    /// file of a folder.
    #[serde(rename = "option", skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ModOption>,
    /// The `FFNx.toml` keys `<FFNxConfig>` sets.
    #[serde(rename = "patch", skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<Patch>,
    /// What the player is to know of the mod, one line each.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// A patch of a game file (SPEC §7 `[[mod.patch]]`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Patch {
    /// The member that holds it: `mod.xml`.
    pub member: String,
    /// The file it patches.
    pub target: String,
    /// The built-in op that applies it.
    pub op: String,
    /// What it sets.
    pub expr: String,
    /// The terms under which it applies, any one of which is enough; none
    /// when it always does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<Vec<BTreeMap<String, Vec<String>>>>,
}

/// A choice: a `<ConfigOption>`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    /// Its `<ID>`.
    pub id: String,
    /// Its `<Name>`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The id of the value it takes when the profile sets none.
    pub default: String,
    /// The values it offers.
    pub values: Vec<Value>,
}

/// One value of a [`Choice`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Value {
    /// The number, as decimal text.
    pub id: String,
    /// Its `Name`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
}

/// An option: one declared folder and when it is on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModOption {
    /// The folder's path.
    pub id: String,
    /// The terms that select it, any one of which is enough.
    pub when: Vec<BTreeMap<String, Vec<String>>>,
    /// The files that belong to the folder.
    pub files: Vec<String>,
}

/// The mod's choices, by index, as the terms of [`when`] read them.
struct Choices {
    /// Each choice's id.
    ids: Vec<String>,
    /// Each choice's numbers.
    offered: Vec<Vec<i64>>,
    /// Each choice's numbers as value ids.
    values: Vec<Vec<String>>,
    /// The JSON of each.
    json: Vec<Choice>,
}

impl Choices {
    /// The choices of `options`: the first of each id, without case. What
    /// cannot be offered is left out: no folder could ask for it.
    fn new(options: &[ConfigOption]) -> Choices {
        let mut choices = Choices {
            ids: Vec::new(),
            offered: Vec::new(),
            values: Vec::new(),
            json: Vec::new(),
        };
        for option in options {
            if option.id.is_empty() || choices.find(&option.id).is_some() {
                continue;
            }
            let mut offered: Vec<(i64, String)> = Vec::new();
            if option.values.is_empty() && option.kind.eq_ignore_ascii_case("Bool") {
                offered = vec![(0, "off".into()), (1, "on".into())];
            }
            for (number, name) in &option.values {
                let Ok(number) = number.parse::<i32>().map(i64::from) else {
                    continue;
                };
                if !offered.iter().any(|(known, _)| *known == number) {
                    offered.push((number, name.clone()));
                }
            }
            let default = option.default.parse::<i32>().ok().map(i64::from);
            if offered.is_empty() {
                let Some(default) = default else {
                    continue;
                };
                offered.push((default, String::new()));
            }
            let at = default.and_then(|d| offered.iter().position(|(n, _)| *n == d));
            let at = at.unwrap_or_default();
            let values: Vec<String> = offered.iter().map(|(n, _)| n.to_string()).collect();
            choices.json.push(Choice {
                id: option.id.clone(),
                name: option.name.clone(),
                default: values[at].clone(),
                values: values
                    .iter()
                    .zip(&offered)
                    .map(|(id, (_, name))| Value {
                        id: id.clone(),
                        name: name.clone(),
                    })
                    .collect(),
            });
            choices.ids.push(option.id.clone());
            choices
                .offered
                .push(offered.into_iter().map(|(n, _)| n).collect());
            choices.values.push(values);
        }
        choices
    }

    /// The index of the choice `id`, without case, as 7th Heaven finds a
    /// setting.
    fn find(&self, id: &str) -> Option<usize> {
        self.ids.iter().position(|known| same(known, id))
    }

    /// `condition` over these choices, or why it cannot be.
    fn expr(&self, condition: &Condition) -> Result<Expr, Why> {
        let all = |children: &[Condition]| {
            children
                .iter()
                .map(|c| self.expr(c))
                .collect::<Result<_, _>>()
        };
        Ok(match condition {
            Condition::All(children) => Expr::All(all(children)?),
            Condition::Any(children) => Expr::Any(all(children)?),
            Condition::Not(child) => Expr::Not(Box::new(self.expr(child)?)),
            Condition::Option(text) => match when::comparison(text) {
                Comparison::Always(held) => Expr::Const(held),
                Comparison::Ffnx(key) => return Err(Why::Ffnx(key)),
                Comparison::Option { id, test } => {
                    let Some(choice) = self.find(&id) else {
                        return Err(Why::Unsupported);
                    };
                    test.map_or(Expr::Const(false), |(op, number)| Expr::Cmp {
                        choice,
                        op,
                        number,
                    })
                }
            },
            Condition::Language(held) => Expr::Const(*held),
            Condition::RuntimeVar => return Err(Why::Live),
            Condition::Unknown => return Err(Why::Unsupported),
        })
    }

    /// The terms of `folder`'s `ActiveWhen` alone, or why it cannot be
    /// compiled: what switches a `Conditional`'s Hext on, which its
    /// conditions on the running game never gate.
    fn active_terms(&self, folder: &Folder) -> Result<Vec<Term>, Why> {
        self.all_terms(folder.active_when.iter().collect())
    }

    /// The terms that switch `folder` on, or why it cannot be compiled.
    fn terms(&self, folder: &Folder) -> Result<Vec<Term>, Why> {
        let mut parts: Vec<&Condition> = folder.active_when.iter().collect();
        if folder.conditional {
            let conditions = folder.conditions.iter().map(|(_, c)| c);
            if parts
                .iter()
                .copied()
                .chain(conditions)
                .any(Condition::is_live)
            {
                return Err(Why::Live);
            }
            if folder
                .conditions
                .iter()
                .any(|(apply_to, _)| !apply_to.is_empty())
            {
                // It is of single files.
                return Err(Why::Unsupported);
            }
            match folder.conditions.first() {
                Some((_, condition)) => parts.push(condition),
                None => return Err(Why::Unsupported),
            }
        }
        self.all_terms(parts)
    }

    /// The terms under which every one of `parts` holds, or why they cannot
    /// be compiled.
    fn all_terms(&self, parts: Vec<&Condition>) -> Result<Vec<Term>, Why> {
        let expr = Expr::All(
            parts
                .into_iter()
                .map(|c| self.expr(c))
                .collect::<Result<_, _>>()?,
        );
        // It has more combinations of choices than umodm writes down.
        when::terms(&expr, &self.offered).map_err(|_| Why::Unsupported)
    }
}

/// Why a folder is not installed.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Why {
    /// It waits on the running game.
    Live,
    /// It waits on this setting of FFNx's.
    Ffnx(String),
    /// Nothing umodm can say of its condition.
    Unsupported,
}

/// The notes for the folders `left` out: one for each kind of reason.
fn left_out(left: &[(String, Why)]) -> Vec<String> {
    let of = |is: fn(&Why) -> bool| -> Vec<&str> {
        let folders = left.iter().filter(|(_, why)| is(why));
        folders.map(|(folder, _)| folder.as_str()).collect()
    };
    let mut settings: Vec<&str> = Vec::new();
    for (_, why) in left {
        if let Why::Ffnx(key) = why
            && !settings.contains(&key.as_str())
        {
            settings.push(key);
        }
    }
    let note = |folders: Vec<&str>, one: &str, many: &str| {
        let (count, listed) = (folders.len(), listed(&folders));
        match count {
            0 => None,
            1 => Some(format!(
                "1 part of this mod is not installed, because {one}: {listed}"
            )),
            _ => Some(format!(
                "{count} parts of this mod are not installed, because {many}: {listed}"
            )),
        }
    };
    let keys = listed(&settings);
    let notes = [
        note(
            of(|why| *why == Why::Live),
            "it turns on and off while you play",
            "they turn on and off while you play",
        ),
        note(
            of(|why| matches!(why, Why::Ffnx(_))),
            &format!("it depends on your FFNx settings ({keys})"),
            &format!("they depend on your FFNx settings ({keys})"),
        ),
        note(
            of(|why| *why == Why::Unsupported),
            "umodm does not support its condition",
            "umodm does not support their conditions",
        ),
    ];
    notes.into_iter().flatten().collect()
}

/// `names` in one line, the first few of many: `a, b, c and 2 more`.
fn listed(names: &[&str]) -> String {
    /// How many are named.
    const SHOWN: usize = 3;
    match names {
        [] => String::new(),
        [only] => (*only).to_string(),
        [first @ .., last] if names.len() <= SHOWN => format!("{} and {last}", first.join(", ")),
        _ => format!(
            "{} and {} more",
            names[..SHOWN].join(", "),
            names.len() - SHOWN
        ),
    }
}

/// Whether two names are the same without case.
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase()
}

/// A declared folder's path: `/` for `\`, outer slashes trimmed; none when
/// that is not a folder inside the archive.
fn folder_path(raw: &str) -> Option<String> {
    let path = raw.replace('\\', "/");
    let path = path.trim_matches('/');
    let valid = !path.is_empty()
        && !path.contains('\0')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..");
    valid.then(|| path.to_string())
}

/// Whether a path under its layer is a Hext file: one under `hext/`, without
/// case, at any depth, as 7th Heaven gathers them.
fn is_hext(relative: &str) -> bool {
    relative
        .split_once('/')
        .is_some_and(|(first, _)| first.eq_ignore_ascii_case("hext"))
}

/// The path of `path` under `folder`, which holds it: what follows as many
/// components as `folder` has. The root, `""`, holds every path whole.
fn under<'a>(path: &'a str, folder: &str) -> &'a str {
    match folder.is_empty() {
        true => path,
        false => path
            .splitn(folder.split('/').count() + 1, '/')
            .last()
            .unwrap_or(path),
    }
}

/// The top folders whose files umodm does not install, each with what its
/// files are and the note that says why they are left out.
const UNPLACED: [(&str, &str, &str); 1] = [(
    "save",
    "save",
    "skipped because umodm does not install saves",
)];

/// The folders 7th Heaven serves music from, the one it serves on Steam
/// first: a layer's track under a later one is left out when an earlier one
/// holds a track of its name, as both land on the same Steam track.
const MUSIC: [&str; 3] = ["music_ogg/", "vgmstream/", "music/vgmstream/"];

/// The music track at a path under its layer: its folder's place in
/// [`MUSIC`] and its name, without case.
fn track(relative: &str) -> Option<(usize, String)> {
    MUSIC.iter().enumerate().find_map(|(rank, folder)| {
        let name = relative
            .get(folder.len()..)
            .filter(|name| !name.is_empty())?;
        relative[..folder.len()]
            .eq_ignore_ascii_case(folder)
            .then(|| (rank, name.to_lowercase()))
    })
}

/// Keeps the files of the layer `layer` that umodm installs: drops what
/// [`Unplaced`] counts, and each music track another of the layer's
/// [`MUSIC`] folders holds first.
fn keep_placed(files: &mut Vec<String>, layer: &str, unplaced: &mut Unplaced) {
    files.retain(|path| unplaced.keep(under(path, layer)));
    let tracks: Vec<Option<(usize, String)>> =
        files.iter().map(|path| track(under(path, layer))).collect();
    let mut at = 0;
    files.retain(|_| {
        let shadowed = tracks[at].as_ref().is_some_and(|(rank, name)| {
            tracks
                .iter()
                .flatten()
                .any(|(other, known)| other < rank && known == name)
        });
        at += 1;
        !shadowed
    });
}

/// `count` and `noun` as words: `1 music file`, `2 music files`.
fn counted(count: usize, noun: &str) -> String {
    let noun = if noun.is_empty() {
        String::new()
    } else {
        format!("{noun} ")
    };
    match count {
        1 => format!("1 {noun}file"),
        _ => format!("{count} {noun}files"),
    }
}

/// Counts of the files left out under each of [`UNPLACED`]'s folders.
#[derive(Default)]
struct Unplaced([usize; UNPLACED.len()]);

impl Unplaced {
    /// Whether the file at `relative`, its path under its layer, is kept;
    /// counts it when it is not.
    fn keep(&mut self, relative: &str) -> bool {
        let top = relative.split('/').next().unwrap_or(relative);
        match UNPLACED
            .iter()
            .position(|(folder, _, _)| top.eq_ignore_ascii_case(folder))
        {
            Some(at) if relative.len() > top.len() => {
                self.0[at] += 1;
                false
            }
            _ => true,
        }
    }

    /// One note per folder that left a file out.
    fn notes(&self, notes: &mut Vec<String>) {
        for ((_, noun, note), count) in UNPLACED.iter().zip(self.0) {
            if count > 0 {
                notes.push(format!("{} {note}", counted(count, noun)));
            }
        }
    }
}

/// `text` as an id: lowercase ASCII letters and digits, every other run of
/// characters one `-`, none at either end.
fn slug(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            if gap && !out.is_empty() {
                out.push('-');
            }
            gap = false;
            out.push(c.to_ascii_lowercase());
        } else {
            gap = true;
        }
    }
    out
}

/// The folder of the artifact that holds the mod, by its `mod.xml`: its top,
/// `""`, else the one folder there with one. None: it is no 7th Heaven mod.
pub fn mod_folder(paths: &[String]) -> Result<Option<String>, String> {
    if paths.iter().any(|path| is_mod_xml(path, "")) {
        return Ok(Some(String::new()));
    }
    let mut folders: Vec<&str> = paths
        .iter()
        .filter_map(|path| path.split_once('/'))
        .filter(|(folder, name)| *folder != "__MACOSX" && same(name, "mod.xml"))
        .map(|(folder, _)| folder)
        .collect();
    folders.sort_unstable();
    match folders.as_slice() {
        [] => Ok(None),
        [folder] => Ok(Some((*folder).to_string())),
        several => Err(format!(
            "the archive contains several mods ({}). Extract it, then add each mod separately",
            several.join(", ")
        )),
    }
}

/// Whether `path` is the `mod.xml` of the mod in `folder`.
pub fn is_mod_xml(path: &str, folder: &str) -> bool {
    below(path, folder).is_some_and(|name| same(name, "mod.xml"))
}

/// `path` relative to `folder`, when it is in it; the top holds every path.
fn below<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    match folder.is_empty() {
        true => Some(path),
        false => path.strip_prefix(folder)?.strip_prefix('/'),
    }
}

/// Compiles the mod in the folder `folder` of an artifact whose files are
/// `paths`, `mod_xml` the bytes of its `mod.xml`.
pub fn compile(paths: &[String], folder: &str, mod_xml: &[u8]) -> Result<Mod, manifest::Error> {
    let manifest = manifest::parse(mod_xml)?;
    let own: Vec<String> = paths
        .iter()
        .filter_map(|path| below(path, folder))
        .map(str::to_string)
        .collect();
    let mut compiled = from_manifest(&own, &manifest);
    if !folder.is_empty() {
        compiled.move_into(folder);
    }
    Ok(compiled)
}

impl Mod {
    /// Has every member lie in `folder`, which placement takes off its path.
    fn move_into(&mut self, folder: &str) {
        let options = self.options.iter_mut().flat_map(|option| &mut option.files);
        let patches = self.patches.iter_mut().map(|patch| &mut patch.member);
        for path in { self.files.iter_mut() }
            .chain(options)
            .chain(patches)
            .chain(&mut self.strip)
        {
            *path = format!("{folder}/{path}");
        }
        self.strip.push(folder.to_string());
    }
}

/// The mod `manifest` describes, over the files `paths`.
fn from_manifest(paths: &[String], manifest: &Manifest) -> Mod {
    let mut notes = Vec::new();
    let choices = Choices::new(&manifest.options);

    // Each declared folder's path, and the distinct ones, compared without
    // case, in manifest order.
    let mut folders: Vec<(String, String)> = Vec::new();
    let mut declared: Vec<Option<usize>> = Vec::new();
    for folder in &manifest.folders {
        // No archive holds a file there.
        let Some(path) = folder_path(&folder.path) else {
            declared.push(None);
            continue;
        };
        let key = path.to_lowercase();
        let at = match folders.iter().position(|(_, k)| *k == key) {
            Some(at) => at,
            None => {
                folders.push((path, key));
                folders.len() - 1
            }
        };
        declared.push(Some(at));
    }

    // Each file belongs to the deepest declared folder that holds it.
    let previews: Vec<String> = manifest
        .previews
        .iter()
        .map(|p| p.replace('\\', "/").trim_matches('/').to_lowercase())
        .collect();
    let mut files = Vec::new();
    let mut members: Vec<Vec<String>> = vec![Vec::new(); folders.len()];
    let mut unplaced = Unplaced::default();
    for path in paths {
        let lower = path.to_lowercase();
        if lower == "mod.xml" || previews.contains(&lower) {
            continue;
        }
        let owner = folders
            .iter()
            .enumerate()
            .filter(|(_, (_, key))| {
                lower
                    .strip_prefix(key.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
            })
            .max_by_key(|(_, (_, key))| key.len())
            .map(|(at, _)| at);
        match owner {
            Some(at) => members[at].push(path.clone()),
            None if manifest.folders.is_empty() || is_hext(path) => files.push(path.clone()),
            // 7th Heaven does not use it either.
            None => {}
        }
    }
    keep_placed(&mut files, "", &mut unplaced);

    // One option per folder, in 7th Heaven's order: each Conditional, then
    // each ModFolder. A folder declared again adds its terms to the option.
    let order = manifest
        .folders
        .iter()
        .zip(&declared)
        .filter(|(f, _)| f.conditional);
    let order = order.chain(
        manifest
            .folders
            .iter()
            .zip(&declared)
            .filter(|(f, _)| !f.conditional),
    );
    // Each folder: its terms, and those of its Hext files.
    type Terms = Option<Vec<Term>>;
    let mut pending: Vec<(usize, Terms, Terms)> = Vec::new();
    let mut left: Vec<(String, Why)> = Vec::new();
    for (folder, at) in order {
        let Some(at) = *at else { continue };
        if members[at].is_empty() {
            continue;
        }
        let path = &folders[at].0;
        // Once per folder: its files drop what umodm does not install.
        if !pending.iter().any(|(f, ..)| *f == at) {
            keep_placed(&mut members[at], path, &mut unplaced);
            if members[at].is_empty() {
                continue;
            }
        }
        let slot = match pending.iter().position(|(f, ..)| *f == at) {
            Some(slot) => slot,
            None => {
                pending.push((at, None, None));
                pending.len() - 1
            }
        };
        match choices.terms(folder) {
            Ok(terms) => {
                let (_, all, hext) = &mut pending[slot];
                hext.get_or_insert_with(Vec::new)
                    .extend(terms.iter().cloned());
                all.get_or_insert_with(Vec::new).extend(terms);
            }
            // 7th Heaven applies an active Conditional's Hext whatever its
            // conditions on the running game say.
            Err(why) => {
                let hext = (folder.conditional
                    && members[at].iter().any(|m| is_hext(under(m, path))))
                .then(|| choices.active_terms(folder).ok())
                .flatten();
                if let Some(terms) = hext {
                    pending[slot].2.get_or_insert_with(Vec::new).extend(terms);
                    // Nothing of it is missing.
                    if members[at].iter().all(|m| is_hext(under(m, path))) {
                        continue;
                    }
                }
                if !left.iter().any(|(known, _)| known == path) {
                    left.push((path.clone(), why));
                }
            }
        }
    }

    // What the terms gathered for a folder write as `when`: none when they
    // never hold.
    let when_of = |terms: Option<Vec<Term>>| {
        let mut terms = terms.filter(|t| !t.is_empty())?;
        if terms.iter().any(Vec::is_empty) {
            terms = vec![Vec::new()];
        }
        let mut when = when::json(&terms, &choices.ids, &choices.values);
        let mut seen = Vec::new();
        when.retain(|term| {
            !seen.contains(term) && {
                seen.push(term.clone());
                true
            }
        });
        Some(when)
    };
    // A folder's Hext files apply apart from its other files.
    let mut options = Vec::new();
    let mut layers = vec![HextLayer {
        folder: "",
        when: vec![BTreeMap::new()],
        files: files.iter().filter(|path| is_hext(path)).cloned().collect(),
    }];
    for (at, terms, hext) in pending {
        let folder = folders[at].0.as_str();
        let (hext_files, others): (Vec<String>, Vec<String>) = std::mem::take(&mut members[at])
            .into_iter()
            .partition(|path| is_hext(under(path, folder)));
        if let Some(when) = when_of(terms).filter(|_| !others.is_empty()) {
            options.push(ModOption {
                id: folder.to_string(),
                when,
                files: others,
            });
        }
        if let Some(when) = when_of(hext).filter(|_| !hext_files.is_empty()) {
            layers.push(HextLayer {
                folder,
                when,
                files: hext_files,
            });
        }
    }
    options.extend(hext_options(&layers, &mut files));

    notes.extend(left_out(&left));
    unplaced.notes(&mut notes);
    // `<FFNxConfig>` patches `FFNx.toml`; `mod.xml` holds the patches.
    let mod_xml = paths
        .iter()
        .find(|path| path.eq_ignore_ascii_case("mod.xml"))
        .map_or("mod.xml", String::as_str);
    let patches = ffnx_patches(&manifest.ffnx, &choices, mod_xml, &mut notes);
    if !patches.is_empty() {
        files.push(mod_xml.to_string());
    }
    let relations = relations(manifest, &mut notes);
    notes.extend(beyond_files(manifest, &relations));

    let id = match slug(&manifest.name) {
        id if id.is_empty() => slug(&manifest.id),
        id => id,
    };
    Mod {
        id,
        name: manifest.name.clone(),
        files,
        strip: folders.into_iter().map(|(path, _)| path).collect(),
        version: manifest.version.clone().filter(|text| !text.is_empty()),
        provides: relations.provides,
        depends: relations.depends,
        conflicts: relations.conflicts,
        load_after: relations.load_after,
        load_before: relations.load_before,
        titles: relations.titles,
        choices: choices.json,
        options,
        patches,
        notes,
    }
}

/// The notes for what `manifest` asks beyond files, `relations` being what it says of
/// other mods.
fn beyond_files(manifest: &Manifest, relations: &Relations) -> Vec<String> {
    let texts = |all: &[String]| -> Vec<String> {
        all.iter().filter(|it| !it.is_empty()).cloned().collect()
    };
    let (code, programs) = (texts(&manifest.code), texts(&manifest.programs));
    let list = |all: &[String]| listed(&all.iter().map(String::as_str).collect::<Vec<_>>());
    let mut notes = Vec::new();
    if !code.is_empty() {
        notes.push(format!(
            "umodm cannot load {}, so parts of this mod may not work",
            list(&code)
        ));
    }
    if !programs.is_empty() {
        let (verb, it) = match programs.len() {
            1 => ("does", "it"),
            _ => ("do", "them"),
        };
        notes.push(format!(
            "{} {verb} not start with the game. Start {it} yourself if the mod needs {it}",
            list(&programs)
        ));
    }
    // What its options ask of other mods', by the names the player knows.
    let (mut mine, mut theirs): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    for constraint in &manifest.constraints {
        let mut options = manifest.options.iter();
        let own = options.find(|it| !it.name.is_empty() && same(&it.id, &constraint.mine));
        let own = own.map_or(constraint.mine.as_str(), |option| option.name.as_str());
        if !mine.contains(&own) {
            mine.push(own);
        }
        let title = guid(&constraint.mod_id).and_then(|id| relations.titles.get(&id));
        let title = title.map_or("", String::as_str);
        if !theirs.contains(&title) {
            theirs.push(title);
        }
    }
    if !mine.is_empty() {
        let who = match mine.contains(&"") {
            true => "this mod".to_string(),
            false if mine.len() == 1 => format!("the option {}", mine[0]),
            false => format!("the options {}", listed(&mine)),
        };
        let others = match theirs.contains(&"") {
            true => "other mods".to_string(),
            false => listed(&theirs),
        };
        notes.push(format!(
            "{who} may not work with some options of {others}. umodm does not check this: if \
             something looks wrong in the game, see the mod's page"
        ));
    }
    notes.extend(manifest.foreign.as_ref().map(|languages| {
        format!(
            "this mod is made for the game in another language ({languages}). It may not work in \
             English"
        )
    }));
    notes
}

/// One layer's Hext files, and when they apply.
struct HextLayer<'a> {
    /// The layer's folder, or `""` for the archive's root.
    folder: &'a str,
    /// When the folder is on, as the Mod JSON writes it.
    when: Vec<BTreeMap<String, Vec<String>>>,
    /// Its Hext files, in member order.
    files: Vec<String>,
}

/// The options that order the Hext files of `layers` as 7th Heaven applies
/// them, `layers` holding the root's first, then each folder's in 7th
/// Heaven's order: each `Conditional`'s, then each `ModFolder`'s.
///
/// 7th Heaven lists the names under the root's `hext/`, then those under each
/// active folder's, repeats included; then, for each name in turn, applies
/// every active folder's file of that name, then the root's (`Wrap.Run`,
/// `RuntimeMod.GetOverrides`). Hext writes bytes, so a name applied again
/// later leaves what its last turn wrote: the names here go in the order of
/// their last place in that list, each with its files in that order. The
/// list here holds every folder's names, whether or not the choices switch
/// it on.
///
/// The names only the root ships come first, so they stay in `files`, which
/// precede the options in member order. Every other file becomes an option of
/// its own, named by its path, on when its folder is; a root file leaves
/// `files` for it.
fn hext_options(layers: &[HextLayer<'_>], files: &mut Vec<String>) -> Vec<ModOption> {
    // Each name, without case: its last place, and the layers and files
    // that ship it.
    type Shipped<'f> = Vec<(usize, &'f String)>;
    let mut names: Vec<(String, (usize, usize), Shipped<'_>)> = Vec::new();
    for (
        layer,
        HextLayer {
            folder,
            files: hext,
            ..
        },
    ) in layers.iter().enumerate()
    {
        for (place, path) in hext.iter().enumerate() {
            let name = under(path, folder)["hext/".len()..].to_lowercase();
            match names.iter_mut().find(|(known, ..)| *known == name) {
                Some((_, last, shipped)) => {
                    *last = (layer, place);
                    shipped.push((layer, path));
                }
                None => names.push((name, (layer, place), vec![(layer, path)])),
            }
        }
    }
    names.sort_by_key(|(_, last, _)| *last);
    let mut options = Vec::new();
    for (_, _, mut shipped) in names {
        if shipped.iter().all(|(layer, _)| *layer == 0) {
            continue;
        }
        shipped.sort_by_key(|(layer, _)| (*layer == 0, *layer));
        for (layer, path) in shipped {
            if layer == 0 {
                files.retain(|file| file != path);
            }
            options.push(ModOption {
                id: path.clone(),
                when: layers[layer].when.clone(),
                files: vec![path.clone()],
            });
        }
    }
    options
}

/// The patches of `FFNx.toml` that `settings` ask for, each held by the
/// member `mod_xml`; those that cannot be set are noted in `notes`.
///
/// 7th Heaven sets a key unless one of its attributes names a setting at
/// another value (`GameLauncher`), the last setting of a key winning. Each
/// patch applies under the terms where its setting is the last of its key
/// whose attributes hold, so at most one sets a key, whatever the choices.
/// 7th Heaven compares an attribute with the setting of that id, with case,
/// of every active mod; an id that names none of this mod's choices reads
/// another mod's, which this format cannot: the key is then set.
fn ffnx_patches(
    settings: &[FfnxSetting],
    choices: &Choices,
    mod_xml: &str,
    notes: &mut Vec<String>,
) -> Vec<Patch> {
    // Each setting 7th Heaven can apply, and when its attributes hold.
    let mut read: Vec<(&FfnxSetting, Expr)> = Vec::new();
    let mut unset: Vec<&str> = Vec::new();
    'settings: for setting in settings {
        let mut tests = Vec::new();
        for (id, wanted) in &setting.when {
            let Ok(wanted) = wanted.parse::<i32>() else {
                unset.push(&setting.key);
                continue 'settings;
            };
            if let Some(choice) = choices.ids.iter().position(|known| known == id) {
                tests.push(Expr::Cmp {
                    choice,
                    op: Op::Eq,
                    number: i64::from(wanted),
                });
            }
        }
        read.push((setting, Expr::All(tests)));
    }
    let mut patches = Vec::new();
    for (at, (setting, holds)) in read.iter().enumerate() {
        let later = read[at + 1..]
            .iter()
            .filter(|(other, _)| other.key == setting.key)
            .map(|(_, holds)| holds.clone())
            .collect();
        let last = Expr::All(vec![holds.clone(), Expr::Not(Box::new(Expr::Any(later)))]);
        let terms = match when::terms(&last, &choices.offered) {
            Ok(terms) if terms.is_empty() => continue,
            Ok(terms) => terms,
            Err(_) => {
                unset.push(&setting.key);
                continue;
            }
        };
        let when = (!terms.iter().any(Vec::is_empty))
            .then(|| when::json(&terms, &choices.ids, &choices.values));
        patches.push(Patch {
            member: mod_xml.to_string(),
            target: FFNX_TOML.to_string(),
            op: "ini".to_string(),
            expr: format!("{} = {}", setting.key, toml_value(&setting.value)),
            when,
        });
    }
    unset.dedup();
    match unset[..] {
        [] => {}
        [only] => notes.push(format!(
            "the FFNx setting {only} is not set, because umodm does not support its condition"
        )),
        _ => notes.push(format!(
            "the FFNx settings {} are not set, because umodm does not support their conditions",
            listed(&unset)
        )),
    }
    patches
}

/// What a mod is to the others: what it provides, needs, forbids, and the
/// order it asks for.
#[derive(Default)]
struct Relations {
    /// [`Mod::provides`].
    provides: Vec<String>,
    /// [`Mod::depends`].
    depends: Vec<String>,
    /// [`Mod::conflicts`].
    conflicts: Vec<String>,
    /// [`Mod::load_after`].
    load_after: Vec<String>,
    /// [`Mod::load_before`].
    load_before: Vec<String>,
    /// [`Mod::titles`].
    titles: BTreeMap<String, String>,
}

/// What `manifest` says of the other mods, as umodm's dependencies,
/// conflicts and order hints; what the player must see to himself is noted in `notes`.
///
/// Each mod provides its `<ID>`, the GUID read as [`guid`] reads it, at its
/// `<Version>` read as [`version`] reads it (0 without one, as 7th Heaven
/// reads it), and names others by theirs. A mod that names itself names
/// nothing.
fn relations(manifest: &Manifest, notes: &mut Vec<String>) -> Relations {
    let mut relations = Relations::default();
    let own = guid(&manifest.id);
    if let Some(id) = &own {
        let at = manifest.version.as_deref().and_then(version);
        let at = at.unwrap_or_else(|| "0".into());
        relations.provides.push(format!("{id}@{at}"));
    }
    // What people call a mod whose ID is none.
    let called = |entry: &CompatEntry| match entry.description.is_empty() {
        true => entry.mod_id.clone(),
        false => entry.description.clone(),
    };
    let unknown = |entries: &[CompatEntry]| -> Vec<String> {
        let entries = entries.iter().filter(|entry| guid(&entry.mod_id).is_none());
        entries
            .map(called)
            .filter(|name| !name.is_empty())
            .collect()
    };
    let list = |all: &[String]| listed(&all.iter().map(String::as_str).collect::<Vec<_>>());
    let other = |entry: &CompatEntry| guid(&entry.mod_id).filter(|id| Some(id) != own.as_ref());
    let push = |list: &mut Vec<String>, item: String| {
        if !list.contains(&item) {
            list.push(item);
        }
    };

    // `GameLauncher` refuses to start while a required mod is inactive, or
    // at a version `Versions` does not list.
    let mut required = Vec::new();
    for entry in &manifest.requires {
        let Some(id) = other(entry) else { continue };
        required.push(id.clone());
        if !entry.description.is_empty() {
            let title = entry.description.clone();
            relations.titles.entry(id.clone()).or_insert(title);
        }
        // Each version, as umodm reads it and as written.
        let mut versions: Vec<(String, &str)> = Vec::new();
        for text in entry.versions.iter().flatten() {
            // `CompatEntry` reads a version it cannot parse as 0.
            let at = version(text).unwrap_or_else(|| "0".into());
            if !versions.iter().any(|(known, _)| *known == at) {
                versions.push((at, text.as_str()));
            }
        }
        match versions.as_slice() {
            [] => push(&mut relations.depends, id),
            [(only, _)] => push(&mut relations.depends, format!("{id}@{only}")),
            // A requirement holds one comparison, not a list of versions. The
            // least of them is the closest bound that keeps every one.
            several => {
                let Some((least, _)) = several.iter().min_by_key(|(at, _)| dotted(at)) else {
                    continue;
                };
                let listed: Vec<&str> = several.iter().map(|(_, text)| *text).collect();
                notes.push(format!(
                    "this mod asks for {} {}. Another version may not work",
                    relations.titles.get(&id).unwrap_or(&id),
                    listed.join(" or ")
                ));
                push(&mut relations.depends, format!("{id}@>={least}"));
            }
        }
    }
    // `GameLauncher` refuses to start beside a forbidden mod whatever its
    // version: `Versions` only picks the message it shows.
    for entry in &manifest.forbids {
        if let Some(id) = other(entry) {
            push(&mut relations.conflicts, id);
        }
    }
    let (needed, refused) = (unknown(&manifest.requires), unknown(&manifest.forbids));
    if !needed.is_empty() {
        notes.push(format!(
            "this mod needs {}. umodm cannot check this: make sure you have it",
            list(&needed)
        ));
    }
    if !refused.is_empty() {
        notes.push(format!(
            "this mod does not work with {}. umodm cannot check this: make sure you do not use it",
            list(&refused)
        ));
    }
    // 7th Heaven's list wins from its top: `<After>X</After>` keeps this mod
    // below X (`AutoSortBasedOnCategory`, `VerifyOrdering`), so X wins over
    // it, and `<Before>X</Before>` keeps it above X, winning over X. A
    // manager order makes its last mod win: the mods providing a `load_after`
    // name come before this one and lose to it, those providing a
    // `load_before` name after it, and win. So `<Before>` becomes
    // `load_after` and `<After>` `load_before`, and the same mod wins.
    // umodm loads a dependency before its dependent whatever the hints, so
    // an `<After>` a mod it requires is left out.
    for (texts, list, word) in [
        (&manifest.before, &mut relations.load_after, "after"),
        (&manifest.after, &mut relations.load_before, "before"),
    ] {
        let mut unknown = Vec::new();
        for text in texts {
            match guid(text) {
                Some(id) if Some(&id) == own.as_ref() => {}
                Some(id) if word == "before" && required.contains(&id) => {}
                Some(id) => push(list, id),
                None if text.is_empty() => {}
                None => push(&mut unknown, text.clone()),
            }
        }
        if !unknown.is_empty() {
            notes.push(format!(
                "this mod asks to load {word} {}. Check your load order",
                listed(&unknown.iter().map(String::as_str).collect::<Vec<_>>())
            ));
        }
    }
    relations
}

/// A mod's ID as .NET's `Guid.Parse` reads it, in its `D`, `N`, `B` or `P`
/// form, written lowercase in the `D` form: `xxxxxxxx-xxxx-xxxx-xxxx-
/// xxxxxxxxxxxx`. None when it is not one.
fn guid(text: &str) -> Option<String> {
    let text = text.trim();
    let bare = text
        .strip_prefix('{')
        .and_then(|t| t.strip_suffix('}'))
        .or_else(|| text.strip_prefix('(').and_then(|t| t.strip_suffix(')')))
        .unwrap_or(text);
    let groups: Vec<&str> = bare.split('-').collect();
    let well_formed = match groups.as_slice() {
        [only] => only.len() == 32 && bare.len() == text.len(),
        groups => groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12]),
    };
    let hex: String = groups.concat();
    if !well_formed || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let hex = hex.to_ascii_lowercase();
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// A 7th Heaven version, a decimal (`1.25`), as an umodm version that
/// compares as the decimal does: its whole part, then one part per digit of
/// its fraction, trailing zeros dropped (`1.2.5`). Written as it is, `1.07`
/// would equal `1.7` and `1.25` follow `1.3`. None when it is not a decimal,
/// digits around at most one point.
fn version(text: &str) -> Option<String> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if whole.len() + fraction.len() == 0 || !digits(whole) || !digits(fraction) {
        return None;
    }
    let whole = match whole.trim_start_matches('0') {
        "" => "0",
        whole if whole.len() > 19 => return None,
        whole => whole,
    };
    let mut out = whole.to_string();
    for digit in fraction.trim_end_matches('0').chars() {
        out.push('.');
        out.push(digit);
    }
    Some(out)
}

/// The parts of a version [`version`] wrote, to compare.
fn dotted(text: &str) -> Vec<u64> {
    text.split('.')
        .filter_map(|part| part.parse().ok())
        .collect()
}

/// An `<FFNxConfig>` value as `FFNx.toml` writes it. 7th Heaven converts the
/// text to the type the key has there; this reads the type from the text: a
/// boolean, an integer, a float, else a string. A list is strings.
fn toml_value(value: &FfnxValue) -> String {
    let text = match value {
        FfnxValue::One(text) => text,
        FfnxValue::List(items) => {
            let items: Vec<String> = items.iter().map(|item| toml_string(item)).collect();
            return format!("[{}]", items.join(", "));
        }
    };
    if text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("false") {
        return text.to_ascii_lowercase();
    }
    if let Ok(number) = text.parse::<i64>() {
        return number.to_string();
    }
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
        && let Ok(number) = i64::from_str_radix(hex, 16)
    {
        return format!("0x{number:X}");
    }
    let numeric = text
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E'));
    if numeric
        && let Ok(number) = text.parse::<f64>()
        && number.is_finite()
    {
        return format!("{number:?}");
    }
    toml_string(text)
}

/// `text` as a TOML basic string.
fn toml_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compiles `xml` over `paths`, as JSON for readable comparisons.
    fn run(xml: &str, paths: &[&str]) -> serde_json::Value {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        let compiled = compile(&paths, "", xml.as_bytes()).expect("compiles");
        serde_json::to_value(compiled).expect("serialises")
    }

    #[test]
    fn a_mod_is_where_its_mod_xml_is() {
        let find = |paths: &[&str]| {
            let paths: Vec<String> = paths.iter().map(|path| path.to_string()).collect();
            mod_folder(&paths)
        };
        assert_eq!(find(&["a/b.txt", "mod.txt"]), Ok(None));
        assert_eq!(find(&["fomod/ModuleConfig.xml", "a/b/mod.xml"]), Ok(None));
        assert_eq!(find(&["MOD.xml", "a/mod.xml"]), Ok(Some(String::new())));
        assert_eq!(
            find(&["__MACOSX/mod.xml", "My Mod/Mod.XML"]),
            Ok(Some("My Mod".into()))
        );
        assert!(find(&["One/mod.xml", "Two/mod.xml"]).is_err());
    }

    #[test]
    fn a_folder_that_wraps_the_mod_is_taken_off() {
        let xml = r#"<ModInfo><Name>Wrapped</Name>
            <ModFolder Folder="always"/>
            <FFNxConfig><enable_uncrop>1</enable_uncrop></FFNxConfig>
          </ModInfo>"#;
        let paths = [
            "My Mod/mod.xml",
            "My Mod/hext/x.txt",
            "My Mod/always/battle/rtaa",
            "readme.txt",
        ];
        let paths: Vec<String> = paths.iter().map(|path| path.to_string()).collect();
        let compiled = compile(&paths, "My Mod", xml.as_bytes()).expect("compiles");
        assert_eq!(compiled.files, ["My Mod/hext/x.txt", "My Mod/mod.xml"]);
        assert_eq!(compiled.strip, ["My Mod/always", "My Mod"]);
        assert_eq!(compiled.options[0].id, "always");
        assert_eq!(compiled.options[0].files, ["My Mod/always/battle/rtaa"]);
        assert_eq!(compiled.patches[0].member, "My Mod/mod.xml");
    }

    #[test]
    fn no_folder_ships_every_root_file_but_the_manifest_and_previews() {
        let xml = "<ModInfo><Name>[Test] No Folders 2</Name><PreviewFile>7h\\p.png</PreviewFile></ModInfo>";
        let compiled = run(
            xml,
            &[
                "mod.xml",
                "7h/p.png",
                "battle/a.bin",
                "hext/x.txt",
                "Music_Ogg/m.ogg",
                "save/save00.ff7",
            ],
        );
        assert_eq!(
            compiled,
            serde_json::json!({
                "id": "test-no-folders-2",
                "name": "[Test] No Folders 2",
                "files": ["battle/a.bin", "hext/x.txt", "Music_Ogg/m.ogg"],
                "notes": [
                    "1 save file skipped because umodm does not install saves",
                ],
            })
        );
    }

    #[test]
    fn folders_with_choices_become_options() {
        let xml = r#"<ModInfo><Name>Choices</Name>
            <ConfigOption><Type>Bool</Type><Default>1</Default><ID>Fx</ID><Name>Effects</Name></ConfigOption>
            <ConfigOption><Type>List</Type><Default>9</Default><ID>Speed</ID>
              <Option Value="0" Name="Slow"/><Option Value="1" Name="Fast"/><Option Value="2" Name="Faster"/>
            </ConfigOption>
            <ConfigOption><Type>Bool</Type><Default>0</Default><ID>fx</ID></ConfigOption>
            <ModFolder Folder="always"/>
            <ModFolder Folder="fx" ActiveWhen="FX = 1"/>
            <ModFolder Folder="speed\fast"><ActiveWhen><Or><Option>Speed = 1</Option><Option>Speed=2</Option></Or></ActiveWhen></ModFolder>
            <ModFolder Folder="never" ActiveWhen="Speed = 7"/>
            <ModFolder Folder="empty" ActiveWhen="Fx = 1"/>
          </ModInfo>"#;
        let compiled = run(
            xml,
            &[
                "mod.xml",
                "always/a.txt",
                "fx/b.txt",
                "speed/fast/c.txt",
                "never/d.txt",
                "loose.txt",
                "hext/h.txt",
            ],
        );
        assert_eq!(
            compiled,
            serde_json::json!({
                "id": "choices",
                "name": "Choices",
                "files": ["hext/h.txt"],
                "strip": ["always", "fx", "speed/fast", "never", "empty"],
                "choice": [
                    { "id": "Fx", "name": "Effects", "default": "1",
                      "values": [{ "id": "0", "name": "off" }, { "id": "1", "name": "on" }] },
                    { "id": "Speed", "default": "0",
                      "values": [{ "id": "0", "name": "Slow" }, { "id": "1", "name": "Fast" },
                                 { "id": "2", "name": "Faster" }] },
                ],
                "option": [
                    { "id": "always", "when": [{}], "files": ["always/a.txt"] },
                    { "id": "fx", "when": [{ "Fx": ["1"] }], "files": ["fx/b.txt"] },
                    { "id": "speed/fast", "when": [{ "Speed": ["1", "2"] }], "files": ["speed/fast/c.txt"] },
                ],
            })
        );
    }

    #[test]
    fn a_file_belongs_to_its_deepest_folder_and_conditionals_come_first() {
        let xml = r#"<ModInfo><Name>Nested</Name>
            <ConfigOption><Type>Bool</Type><Default>0</Default><ID>Deep</ID></ConfigOption>
            <ModFolder Folder="Layer"/>
            <Conditional Folder="layer\Deep" ActiveWhen="Deep = 1"><And/></Conditional>
            <ModFolder Folder="Layer/deep" ActiveWhen="Deep = 0"/>
            <ModFolder Folder="Layer2"/>
          </ModInfo>"#;
        let compiled = run(
            xml,
            &[
                "layer/a.txt",
                "Layer/Deep/b.txt",
                "layer/deeper/c.txt",
                "layer2/d.txt",
            ],
        );
        assert_eq!(
            compiled["strip"],
            serde_json::json!(["Layer", "layer/Deep", "Layer2"])
        );
        // The Conditional's place, both entries' terms.
        assert_eq!(
            compiled["option"],
            serde_json::json!([
                { "id": "layer/Deep", "when": [{ "Deep": ["1"] }, { "Deep": ["0"] }], "files": ["Layer/Deep/b.txt"] },
                { "id": "Layer", "when": [{}], "files": ["layer/a.txt", "layer/deeper/c.txt"] },
                { "id": "Layer2", "when": [{}], "files": ["layer2/d.txt"] },
            ])
        );
    }

    /// The English release's files are what the game file follows, so a folder
    /// for another language never holds.
    #[test]
    fn a_folder_of_one_language_goes_with_the_english_release() {
        let xml = r#"<ModInfo><Name>Words</Name>
            <GameLanguage>EN, FR</GameLanguage>
            <ConfigOption><Type>Bool</Type><Default>1</Default><ID>Fix</ID></ConfigOption>
            <ModFolder Folder="en"><ActiveWhen><And><Option>Fix = 1</Option><GameLanguage>EN</GameLanguage></And></ActiveWhen></ModFolder>
            <ModFolder Folder="fr"><ActiveWhen><GameLanguage>FR</GameLanguage></ActiveWhen></ModFolder>
            <ModFolder Folder="all"><ActiveWhen><GameLanguage>any</GameLanguage></ActiveWhen></ModFolder>
          </ModInfo>"#;
        let compiled = run(xml, &["en/a", "fr/b", "all/c"]);
        assert_eq!(
            compiled["option"],
            serde_json::json!([
                { "id": "en", "when": [{ "Fix": ["1"] }], "files": ["en/a"] },
                { "id": "all", "when": [{}], "files": ["all/c"] },
            ])
        );
        let french = run(
            r#"<ModInfo><Name>Mots</Name><GameLanguage>FR</GameLanguage><ModFolder Folder="a"/></ModInfo>"#,
            &["a/b"],
        );
        assert_eq!(french["notes"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn a_folder_waiting_on_the_game_is_left_out_and_named() {
        let xml = r#"<ModInfo><Name>Live</Name>
            <ConfigOption><Type>Bool</Type><Default>1</Default><ID>On</ID></ConfigOption>
            <Conditional Folder="Event\Wallmarket" ActiveWhen="On = 1"><RuntimeVar Var="FieldID" Values="214"/></Conditional>
            <ModFolder Folder="ffnx" ActiveWhen="ffnx_enable_lighting = 1"/>
            <ModFolder Folder="other" ActiveWhen="Missing = 1"/>
            <ModFolder Folder="base"/>
          </ModInfo>"#;
        let compiled = run(
            xml,
            &["Event/Wallmarket/a.bin", "ffnx/b", "other/c", "base/d"],
        );
        assert_eq!(
            compiled["option"],
            serde_json::json!([{ "id": "base", "when": [{}], "files": ["base/d"] }])
        );
        assert_eq!(
            compiled["notes"],
            serde_json::json!([
                "1 part of this mod is not installed, because it turns on and off while you play: Event/Wallmarket",
                "1 part of this mod is not installed, because it depends on your FFNx settings (enable_lighting): ffnx",
                "1 part of this mod is not installed, because umodm does not support its condition: other",
            ])
        );
    }

    /// What IFRIT, a mod of the interface, asks: 18 lines once.
    #[test]
    fn what_many_folders_share_is_one_line() {
        let mut xml = String::from(
            r#"<ModInfo><Name>Interface</Name><Version>2,10</Version>
            <ConfigOption><Type>List</Type><Default>0</Default><ID>font</ID><Name>Font</Name>
              <Option Value="0" Name="A"/><Option Value="2" Name="B"/></ConfigOption>
            <Conditional Folder="Fix"><RuntimeVar Var="PPV" Values="1"/></Conditional>
            <Conditional Folder="Echo"><RuntimeVar Var="Byte:0x719C60" Values="1"/></Conditional>
            <Unheard/><Compatibility>"#,
        );
        for (value, theirs) in [(2, "main"), (2, "battle"), (0, "fonts")] {
            xml += &format!(
                "<Setting><MyID>font</MyID><MyValue>{value}</MyValue>\
                 <ModID>4cbb8a22-3f87-483d-ab8c-81089a875f23</ModID>\
                 <TheirID>{theirs}</TheirID><Require>0</Require></Setting>"
            );
        }
        xml += "</Compatibility>";
        let mut paths = vec!["readme.txt".to_string(), "Fix/a".into(), "Echo/a".into()];
        for layout in ["Wide", "Split", "Full", "Alt", "Font"] {
            xml += &format!(r#"<ModFolder Folder="{layout}" ActiveWhen="ffnx_aspect_ratio = 1"/>"#);
            paths.push(format!("{layout}/a"));
        }
        xml += "</ModInfo>";
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let compiled = run(&xml, &paths);
        assert_eq!(compiled["version"], "2.10");
        assert_eq!(
            compiled["notes"],
            serde_json::json!([
                "2 parts of this mod are not installed, because they turn on and off while you play: Fix and Echo",
                "5 parts of this mod are not installed, because they depend on your FFNx settings (aspect_ratio): Wide, Split, Full and 2 more",
                "the option Font may not work with some options of other mods. umodm does not check this: if something looks wrong in the game, see the mod's page",
            ])
        );
    }

    #[test]
    fn hext_files_apply_in_7th_heavens_order() {
        let xml = r#"<ModInfo><Name>Hext</Name>
            <ConfigOption><Type>Bool</Type><Default>1</Default><ID>A</ID></ConfigOption>
            <ModFolder Folder="a" ActiveWhen="A = 1"/>
            <ModFolder Folder="b" ActiveWhen="A = 0"/>
            <Conditional Folder="c" ActiveWhen="A = 1"><RuntimeVar Var="FieldID" Values="1"/></Conditional>
          </ModInfo>"#;
        let compiled = run(
            xml,
            &[
                "HEXT/x.txt",
                "hext/deep/y.txt",
                "a/hext/X.txt",
                "a/hext/z.txt",
                "a/music_ogg/t.ogg",
                "a/vgmstream/T.ogg",
                "b/hext/z.txt",
                "b/SAVE/s.ff7",
                "c/hext/w.txt",
                "c/field/f.bin",
            ],
        );
        // A name only the root ships applies first; a shared name applies
        // when its last folder does, the root's file last.
        assert_eq!(compiled["files"], serde_json::json!(["hext/deep/y.txt"]));
        assert_eq!(
            compiled["option"],
            serde_json::json!([
                { "id": "a", "when": [{ "A": ["1"] }], "files": ["a/music_ogg/t.ogg"] },
                { "id": "c/hext/w.txt", "when": [{ "A": ["1"] }], "files": ["c/hext/w.txt"] },
                { "id": "a/hext/X.txt", "when": [{ "A": ["1"] }], "files": ["a/hext/X.txt"] },
                { "id": "HEXT/x.txt", "when": [{}], "files": ["HEXT/x.txt"] },
                { "id": "a/hext/z.txt", "when": [{ "A": ["1"] }], "files": ["a/hext/z.txt"] },
                { "id": "b/hext/z.txt", "when": [{ "A": ["0"] }], "files": ["b/hext/z.txt"] },
            ])
        );
        assert_eq!(
            compiled["notes"],
            serde_json::json!([
                "1 part of this mod is not installed, because it turns on and off while you play: c",
                "1 save file skipped because umodm does not install saves",
            ])
        );
    }
}
