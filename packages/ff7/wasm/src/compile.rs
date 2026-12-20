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
//! A folder that waits on the running game, or on anything else that is not
//! the player's choices, is left out and named in `notes`.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::manifest::{self, Condition, ConfigOption, Folder, Manifest};
use crate::when::{self, Comparison, Expr, MOST_COMBINATIONS, Term};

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
    /// One choice per `<ConfigOption>`.
    #[serde(rename = "choice", skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// One option per declared folder that can be on.
    #[serde(rename = "option", skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ModOption>,
    /// What this format could not honour, one line each.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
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
    /// cannot be offered is noted in `notes`.
    fn new(options: &[ConfigOption], notes: &mut Vec<String>) -> Choices {
        let mut choices = Choices {
            ids: Vec::new(),
            offered: Vec::new(),
            values: Vec::new(),
            json: Vec::new(),
        };
        for option in options {
            if option.id.is_empty() {
                notes.push(format!(
                    "ConfigOption {:?} has no ID: left out",
                    option.name
                ));
                continue;
            }
            if choices.find(&option.id).is_some() {
                continue;
            }
            let mut offered: Vec<(i64, String)> = Vec::new();
            if option.values.is_empty() && option.kind.eq_ignore_ascii_case("Bool") {
                offered = vec![(0, "off".into()), (1, "on".into())];
            }
            for (number, name) in &option.values {
                match number.parse::<i32>() {
                    Ok(n) if offered.iter().any(|(o, _)| *o == i64::from(n)) => {}
                    Ok(n) => offered.push((i64::from(n), name.clone())),
                    Err(_) => notes.push(format!(
                        "ConfigOption {}'s value {number:?} is not a number: left out",
                        option.id
                    )),
                }
            }
            let default = option.default.parse::<i32>().ok().map(i64::from);
            if offered.is_empty() {
                let Some(default) = default else {
                    notes.push(format!(
                        "ConfigOption {} offers no value: left out",
                        option.id
                    ));
                    continue;
                };
                notes.push(format!(
                    "ConfigOption {} offers no value: only its default, {default}",
                    option.id
                ));
                offered.push((default, String::new()));
            }
            let at = match default.and_then(|d| offered.iter().position(|(n, _)| *n == d)) {
                Some(at) => at,
                None => {
                    notes.push(format!(
                        "ConfigOption {}'s default {:?} is not one of its values: {} instead",
                        option.id, option.default, offered[0].0
                    ));
                    0
                }
            };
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
    fn expr(&self, condition: &Condition) -> Result<Expr, String> {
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
                Comparison::Ffnx(key) => return Err(format!("reads the FFNx option {key}")),
                Comparison::Option { id, test } => {
                    let Some(choice) = self.find(&id) else {
                        return Err(format!(
                            "reads ConfigOption {id}, which the mod does not declare"
                        ));
                    };
                    test.map_or(Expr::Const(false), |(op, number)| Expr::Cmp {
                        choice,
                        op,
                        number,
                    })
                }
            },
            Condition::RuntimeVar(var) => {
                return Err(format!("turns on by live game state ({var})"));
            }
            Condition::Unknown(what) => {
                return Err(format!(
                    "has a condition this format does not read ({what})"
                ));
            }
        })
    }

    /// The terms that switch `folder` on, or why it cannot be compiled.
    fn terms(&self, folder: &Folder) -> Result<Vec<Term>, String> {
        let mut parts: Vec<&Condition> = folder.active_when.iter().collect();
        if folder.conditional {
            let conditions = folder.conditions.iter().map(|(_, c)| c);
            if let Some(var) = parts
                .iter()
                .copied()
                .chain(conditions)
                .find_map(Condition::live)
            {
                return Err(format!("turns on by live game state ({var})"));
            }
            if folder
                .conditions
                .iter()
                .any(|(apply_to, _)| !apply_to.is_empty())
            {
                return Err("gates its files one by one (ApplyTo)".into());
            }
            match folder.conditions.first() {
                Some((_, condition)) => parts.push(condition),
                None => return Err("declares no condition for its files".into()),
            }
        }
        let expr = Expr::All(
            parts
                .into_iter()
                .map(|c| self.expr(c))
                .collect::<Result<_, _>>()?,
        );
        when::terms(&expr, &self.offered).map_err(|combinations| {
            format!(
                "depends on {combinations} combinations of choices, more than {MOST_COMBINATIONS}"
            )
        })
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

/// A path's components, `hext` first without case: `Some(true)` for a file
/// directly in it, `Some(false)` for one deeper, none for one elsewhere.
fn hext(relative: &str) -> Option<bool> {
    let mut parts = relative.split('/');
    let first = parts.next()?;
    (first.eq_ignore_ascii_case("hext") && parts.next().is_some()).then(|| parts.next().is_none())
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

/// The top folders whose files land nowhere FFNx reads on Steam without
/// changing shipped files, each with what its files are and the note that
/// says why they are left out.
const UNPLACED: [(&str, &str, &str); 2] = [
    (
        "music_ogg",
        "music",
        "under music_ogg/ left out: FFNx on Steam plays music from data/music_ogg, which umodm does \
         not change",
    ),
    (
        "save",
        "save",
        "under save/ left out: umodm does not replace the player's saves",
    ),
];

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

/// Compiles the artifact whose files are `paths`, `mod_xml` the bytes of its
/// `mod.xml` if it has one.
pub fn compile(paths: &[String], mod_xml: Option<&[u8]>) -> Result<Mod, manifest::Error> {
    let Some(xml) = mod_xml else {
        let mut unplaced = Unplaced::default();
        let files = paths
            .iter()
            .filter(|path| unplaced.keep(path))
            .cloned()
            .collect();
        let mut notes = Vec::new();
        unplaced.notes(&mut notes);
        return Ok(Mod {
            files,
            notes,
            ..Mod::default()
        });
    };
    let manifest = manifest::parse(xml)?;
    Ok(from_manifest(paths, &manifest))
}

/// The mod `manifest` describes, over the files `paths`.
fn from_manifest(paths: &[String], manifest: &Manifest) -> Mod {
    let mut notes = Vec::new();
    let choices = Choices::new(&manifest.options, &mut notes);

    // Each declared folder's path, and the distinct ones, compared without
    // case, in manifest order.
    let mut folders: Vec<(String, String)> = Vec::new();
    let mut declared: Vec<Option<usize>> = Vec::new();
    for folder in &manifest.folders {
        let kind = if folder.conditional {
            "Conditional"
        } else {
            "ModFolder"
        };
        let Some(path) = folder_path(&folder.path) else {
            notes.push(format!(
                "{kind} folder {:?} is not a folder inside the archive: left out",
                folder.path
            ));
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
    let mut left_at_root = 0;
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
            None if manifest.folders.is_empty() || hext(path) == Some(true) => {
                if unplaced.keep(path) {
                    files.push(path.clone());
                }
            }
            None => left_at_root += 1,
        }
    }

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
    let mut pending: Vec<(usize, Option<Vec<Term>>)> = Vec::new();
    for (folder, at) in order {
        let Some(at) = *at else { continue };
        if members[at].is_empty() {
            continue;
        }
        // Once per folder: its files drop what lands nowhere FFNx reads.
        if !pending.iter().any(|(f, _)| *f == at) {
            let folder = &folders[at].0;
            members[at].retain(|path| unplaced.keep(under(path, folder)));
            if members[at].is_empty() {
                continue;
            }
        }
        let slot = match pending.iter().position(|(f, _)| *f == at) {
            Some(slot) => slot,
            None => {
                pending.push((at, None));
                pending.len() - 1
            }
        };
        match choices.terms(folder) {
            Ok(terms) => pending[slot].1.get_or_insert_with(Vec::new).extend(terms),
            Err(why) => {
                let kind = if folder.conditional {
                    "Conditional"
                } else {
                    "ModFolder"
                };
                notes.push(format!("{kind} folder {} {why}: left out", folders[at].0));
            }
        }
    }
    let options: Vec<ModOption> = pending
        .into_iter()
        .filter_map(|(at, terms)| {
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
            Some(ModOption {
                id: folders[at].0.clone(),
                when,
                files: std::mem::take(&mut members[at]),
            })
        })
        .collect();

    if left_at_root > 0 {
        notes.push(format!(
            "{} outside every declared folder left out: 7th Heaven serves them only while every folder \
             is off",
            counted(left_at_root, "")
        ));
    }
    unplaced.notes(&mut notes);
    hext_notes(&files, &options, &mut notes);
    notes.extend(manifest.notes.iter().cloned());
    let mut seen = Vec::new();
    notes.retain(|note| {
        !seen.contains(note) && {
            seen.push(note.clone());
            true
        }
    });

    let id = match slug(&manifest.name) {
        id if id.is_empty() => slug(&manifest.id),
        id => id,
    };
    Mod {
        id,
        name: manifest.name.clone(),
        files,
        strip: folders.into_iter().map(|(path, _)| path).collect(),
        choices: choices.json,
        options,
        notes,
    }
}

/// Notes on the hext files among the members: those deeper than
/// `<layer>/hext/<name>`, and the names more than one part ships.
fn hext_notes(files: &[String], options: &[ModOption], notes: &mut Vec<String>) {
    let parts = std::iter::once(("files".to_string(), files, "")).chain(options.iter().map(|o| {
        (
            format!("option {}", o.id),
            o.files.as_slice(),
            o.id.as_str(),
        )
    }));
    let mut names: Vec<(String, Vec<String>)> = Vec::new();
    for (part, members, layer) in parts {
        for path in members {
            let relative = under(path, layer);
            match hext(relative) {
                Some(true) => {
                    let name = &relative["hext/".len()..];
                    match names.iter_mut().find(|(n, _)| same(n, name)) {
                        Some((_, owners)) if owners.contains(&part) => {}
                        Some((_, owners)) => owners.push(part.clone()),
                        None => names.push((name.to_string(), vec![part.clone()])),
                    }
                }
                Some(false) => notes.push(format!(
                    "{path} is deeper than <layer>/hext/<name>: FFNx reads only files directly in its hext \
                     folder"
                )),
                None => {}
            }
        }
    }
    for (name, owners) in names.into_iter().filter(|(_, owners)| owners.len() > 1) {
        let from = match owners.as_slice() {
            [first, second] => format!("{first} and {second}"),
            [first, second, third] => format!("{first}, {second} and {third}"),
            [first, second, rest @ ..] => {
                format!("{first}, {second} and {} more parts", rest.len())
            }
            _ => owners.join(" and "),
        };
        notes.push(format!(
            "hext {name} comes from {from}: 7th Heaven applies each; FFNx gets one file per name, the \
             first in member order"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compiles `xml` over `paths`, as JSON for readable comparisons.
    fn run(xml: &str, paths: &[&str]) -> serde_json::Value {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        let compiled = compile(&paths, Some(xml.as_bytes())).expect("compiles");
        serde_json::to_value(compiled).expect("serialises")
    }

    #[test]
    fn no_mod_xml_ships_every_file() {
        let paths = vec!["a/b.txt".to_string(), "mod.txt".to_string()];
        let compiled = compile(&paths, None).expect("compiles");
        assert_eq!(
            compiled,
            Mod {
                files: paths,
                ..Mod::default()
            }
        );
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
                "files": ["battle/a.bin", "hext/x.txt"],
                "notes": [
                    "1 music file under music_ogg/ left out: FFNx on Steam plays music from \
                     data/music_ogg, which umodm does not change",
                    "1 save file under save/ left out: umodm does not replace the player's saves",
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
                "notes": [
                    "ConfigOption Speed's default \"9\" is not one of its values: 0 instead",
                    "1 file outside every declared folder left out: 7th Heaven serves them only while \
                     every folder is off",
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
                "Conditional folder Event/Wallmarket turns on by live game state (FieldID): left out",
                "ModFolder folder ffnx reads the FFNx option enable_lighting: left out",
                "ModFolder folder other reads ConfigOption Missing, which the mod does not declare: left out",
            ])
        );
    }

    #[test]
    fn hext_files_are_applied_and_their_clashes_named() {
        let xml = r#"<ModInfo><Name>Hext</Name>
            <ConfigOption><Type>Bool</Type><Default>1</Default><ID>A</ID></ConfigOption>
            <ModFolder Folder="a" ActiveWhen="A = 1"/>
            <ModFolder Folder="b" ActiveWhen="A = 0"/>
          </ModInfo>"#;
        let compiled = run(
            xml,
            &[
                "HEXT/x.txt",
                "hext/deep/y.txt",
                "a/hext/X.txt",
                "a/hext/z.txt",
                "b/hext/z.txt",
                "b/SAVE/s.ff7",
            ],
        );
        assert_eq!(compiled["files"], serde_json::json!(["HEXT/x.txt"]));
        assert_eq!(
            compiled["option"][1]["files"],
            serde_json::json!(["b/hext/z.txt"])
        );
        assert_eq!(
            compiled["notes"],
            serde_json::json!([
                "1 file outside every declared folder left out: 7th Heaven serves them only while \
                 every folder is off",
                "1 save file under save/ left out: umodm does not replace the player's saves",
                "hext x.txt comes from files and option a: 7th Heaven applies each; FFNx gets one file \
                 per name, the first in member order",
                "hext z.txt comes from option a and option b: 7th Heaven applies each; FFNx gets one \
                 file per name, the first in member order",
            ])
        );
    }
}
