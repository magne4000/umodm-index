//! The `manifest` format: a mod for Helldivers 2 with the `manifest.json` its
//! mod managers read, compiled to the Mod JSON umodm reads (SPEC §12
//! `[[mod]]`).
//!
//! The manifest names the folders whose patches go together: an option brings
//! its folders, unless the user turns it off, and those of the variant picked of
//! it. Without options, the patches beside the manifest are the mod.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::manifest::{Manifest, Part, Parts};

/// The bytes of the artifact's file at a path, when `reads` matched it.
pub type Bytes<'a> = dyn Fn(&str) -> Option<&'a [u8]> + 'a;

const MANIFEST: &str = "manifest.json";

/// The value of an option that is on, and of one that is off.
const YES: &str = "yes";
const NO: &str = "no";

/// The mod's files, and what is made of them so far.
struct Mod<'p> {
    /// The manifest's folder, with a `/` at its end; empty at the top.
    root: &'p str,
    paths: &'p [&'p str],
    choices: Vec<Value>,
    /// Each folder some choice brings, with the terms under which one does.
    folders: Vec<(String, Vec<Value>)>,
    notes: Vec<String>,
}

/// Compiles the artifact whose files are `paths`. `None`: it has no manifest a
/// mod manager reads, or no patch of the game's archives.
pub fn compile(paths: &[&str], bytes: &Bytes<'_>) -> Result<Option<Value>, String> {
    let named = paths.iter().filter(|path| name(path) == MANIFEST);
    let Some(own) = named.min_by_key(|path| path.matches('/').count()) else {
        return Ok(None);
    };
    if !paths.iter().any(|path| is_patch(path)) {
        return Ok(None);
    }
    let read = bytes(own).ok_or_else(|| format!("{own} could not be read"))?;
    let Some(manifest) = Manifest::read(read) else {
        return Ok(None);
    };
    let mut made = Mod {
        root: &own[..own.len() - MANIFEST.len()],
        paths,
        choices: Vec::new(),
        folders: Vec::new(),
        notes: Vec::new(),
    };
    match manifest.parts {
        Parts::Whole => made.bring("", None),
        Parts::One(folders) => made.pick(folders),
        Parts::Each(parts) => made.options(&parts),
    }
    Ok(Some(made.json(&manifest.name)))
}

impl<'p> Mod<'p> {
    /// One of `folders`, the first unless the user says otherwise.
    fn pick(&mut self, folders: Vec<String>) {
        let variants: Vec<Part> = folders
            .into_iter()
            .map(|folder| Part {
                name: folder.clone(),
                include: vec![folder],
                ..Part::default()
            })
            .collect();
        match &variants[..] {
            [] => self.bring("", None),
            [only] => self.bring(&only.include[0], None),
            _ => {
                let ids = ids(&variants);
                self.offer(
                    "variant",
                    "Variant",
                    &Part::default(),
                    &variants,
                    &ids,
                    false,
                );
            }
        }
    }

    /// Each of `parts` unless the user turns it off.
    fn options(&mut self, parts: &[Part]) {
        // A mod of one part is that part: to turn it off is to turn off the mod.
        let alone = parts.len() == 1;
        for (part, id) in parts.iter().zip(ids(parts)) {
            match &part.variants[..] {
                [] if alone => {
                    for folder in &part.include {
                        self.bring(folder, None);
                    }
                }
                [] if part.include.is_empty() => {}
                [] => {
                    let values = json!([
                        { "id": YES, "name": "Yes" },
                        { "id": NO, "name": "No" },
                    ]);
                    self.ask(&id, &part.name, part, YES, values);
                    for folder in &part.include {
                        self.bring(folder, Some(json!({ &id: [YES] })));
                    }
                }
                variants => {
                    let of = ids(variants);
                    // Before the variant's, which win.
                    for folder in &part.include {
                        self.bring(folder, Some(json!({ &id: of })));
                    }
                    self.offer(&id, &part.name, part, variants, &of, !alone);
                }
            }
        }
    }

    /// A choice of one of `variants`, by their ids `of`, or of none with `off`.
    fn offer(
        &mut self,
        id: &str,
        name: &str,
        part: &Part,
        variants: &[Part],
        of: &[String],
        off: bool,
    ) {
        let mut values: Vec<Value> = variants
            .iter()
            .zip(of)
            .map(|(variant, id)| {
                let mut value = Map::new();
                value.insert("id".into(), json!(id));
                self.describe(&mut value, &variant.name, variant);
                Value::Object(value)
            })
            .collect();
        if off {
            values.push(json!({ "id": NO, "name": "None" }));
        }
        self.ask(id, name, part, &of[0], Value::Array(values));
        for (variant, value) in variants.iter().zip(of) {
            for folder in &variant.include {
                self.bring(folder, Some(json!({ id: [value] })));
            }
        }
    }

    fn ask(&mut self, id: &str, name: &str, part: &Part, default: &str, values: Value) {
        let mut choice = Map::new();
        choice.insert("id".into(), json!(id));
        choice.insert("default".into(), json!(default));
        choice.insert("values".into(), values);
        self.describe(&mut choice, name, part);
        self.choices.push(Value::Object(choice));
    }

    /// What the manifest tells of a choice or a value.
    fn describe(&self, told: &mut Map<String, Value>, name: &str, part: &Part) {
        if !name.is_empty() {
            told.insert("name".into(), json!(name));
        }
        if !part.about.is_empty() && part.about != name {
            told.insert("about".into(), json!(part.about));
        }
        let image = part.image.as_deref().and_then(|image| self.find(image));
        if let Some(image) = image {
            told.insert("image".into(), json!(image));
        }
    }

    /// The file the manifest calls `path`, whatever its case.
    fn find(&self, path: &str) -> Option<&str> {
        let wanted = format!("{}{}", self.root, slashed(path));
        let mut paths = self.paths.iter();
        paths
            .find(|path| path.eq_ignore_ascii_case(&wanted))
            .copied()
    }

    /// The files of `folder`, a path of the manifest's, while `when` holds, or
    /// always.
    fn bring(&mut self, folder: &str, when: Option<Value>) {
        let folder = slashed(folder);
        let when = when.unwrap_or_else(|| json!({}));
        if self.files(&folder).next().is_none() {
            self.notes.push(if folder.is_empty() {
                format!("there are no mod files beside {MANIFEST}")
            } else {
                format!("the folder {folder}, listed in {MANIFEST}, contains no mod files")
            });
            return;
        }
        let same = |(known, _): &&mut (String, Vec<Value>)| known.eq_ignore_ascii_case(&folder);
        match self.folders.iter_mut().find(same) {
            Some((_, terms)) => terms.push(when),
            None => self.folders.push((folder, vec![when])),
        }
    }

    /// The patches in `folder` itself.
    fn files(&self, folder: &str) -> impl Iterator<Item = &'p str> + use<'p> {
        let folder = if folder.is_empty() {
            self.root.to_owned()
        } else {
            format!("{}{folder}/", self.root)
        };
        self.paths.iter().copied().filter(move |path| {
            let (own, file) = path.split_at(path.len() - name(path).len());
            own.eq_ignore_ascii_case(&folder) && is_patch(file)
        })
    }

    fn json(self, name: &str) -> Value {
        let always = json!({});
        let mut files: Vec<Value> = Vec::new();
        let mut options: Vec<Value> = Vec::new();
        let mut placed: BTreeSet<&str> = BTreeSet::new();
        for (folder, when) in &self.folders {
            let own: Vec<&str> = self.files(folder).collect();
            placed.extend(&own);
            let own = own.into_iter().map(land);
            // An option for each folder keeps their order, which is that of the
            // patches in the game.
            if self.choices.is_empty() {
                files.extend(own);
            } else {
                let when = if when.contains(&always) {
                    vec![&always]
                } else {
                    when.iter().collect()
                };
                let id = if folder.is_empty() { "." } else { folder };
                let own: Vec<Value> = own.collect();
                options.push(json!({ "id": id, "when": when, "files": own }));
            }
        }
        let mut notes = self.notes;
        let left = self
            .paths
            .iter()
            .filter(|path| is_patch(path) && !placed.contains(*path))
            .count();
        if left > 0 {
            let files = if left == 1 { "file" } else { "files" };
            notes.push(format!(
                "not installed: {left} {files} not listed in {MANIFEST}"
            ));
        }
        let mut made = Map::new();
        made.insert("id".into(), json!(""));
        made.insert("name".into(), json!(name));
        for (key, list) in [
            ("files", files),
            ("choice", self.choices),
            ("option", options),
        ] {
            if !list.is_empty() {
                made.insert(key.into(), Value::Array(list));
            }
        }
        if !notes.is_empty() {
            made.insert("notes".into(), json!(notes));
        }
        Value::Object(made)
    }
}

/// The id of each of `parts`: its name, so that what the user picked stays with
/// the next version of the mod.
fn ids(parts: &[Part]) -> Vec<String> {
    let mut taken: BTreeSet<String> = BTreeSet::from([NO.to_owned()]);
    parts
        .iter()
        .map(|part| {
            let words = part.name.split(|c: char| !c.is_alphanumeric());
            let words: Vec<String> = words
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase)
                .collect();
            let name = if words.is_empty() {
                "option".to_owned()
            } else {
                words.join("-")
            };
            let mut id = name.clone();
            let mut again = 1;
            while !taken.insert(id.clone()) {
                again += 1;
                id = format!("{name}-{again}");
            }
            id
        })
        .collect()
}

/// Where a patch goes.
fn land(path: &str) -> Value {
    json!({ "file": path, "to": format!("game:data/{}", name(path)) })
}

/// A folder's path as the archive writes it.
fn slashed(path: &str) -> String {
    let path = path.replace('\\', "/");
    let parts: Vec<&str> = path
        .split('/')
        .filter(|part| !matches!(*part, "" | "."))
        .collect();
    parts.join("/")
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether the file at `path` patches an archive of the game: sixteen digits and
/// letters, `.patch_`, a number, and what the patch keeps beside it.
fn is_patch(path: &str) -> bool {
    let Some((archive, rest)) = name(path).split_once(".patch_") else {
        return false;
    };
    let (number, kind) = rest.split_once('.').unwrap_or((rest, ""));
    archive.len() == 16
        && archive.bytes().all(|b| b.is_ascii_alphanumeric())
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
        && matches!(kind, "" | "stream" | "gpu_resources")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "0123456789abcdef.patch_0";

    /// Compiles a mod of the manifest `text` and a patch in each of `folders`.
    fn made(text: &str, folders: &[&str]) -> Value {
        let mut paths: Vec<String> = vec![MANIFEST.into(), "art/one.png".into()];
        paths.extend(folders.iter().map(|folder| format!("{folder}{PATCH}")));
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let bytes = |path: &str| (path == MANIFEST).then_some(text.as_bytes());
        compile(&paths, &bytes).unwrap().unwrap()
    }

    fn files(value: &Value) -> Vec<&str> {
        let files = value["files"].as_array().unwrap();
        files
            .iter()
            .map(|file| file["file"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn options_are_on_and_one_variant_is_picked() {
        let made = made(
            r#"{"Version": 1, "Name": "Lights", "Options": [
              {"Name": "Lamps", "Description": "Lit", "Include": ["Lamps"], "Image": "art\\one.png"},
              {"Name": "Glow", "Include": ["base"], "SubOptions": [
                {"Name": "Red", "Include": ["glow/red"]},
                {"Name": "Blue", "Include": ["glow/blue", "Lamps"]}]},
              {"Name": "Words", "Description": "Nothing to install"}]}"#,
            &["lamps/", "base/", "glow/red/", "glow/blue/", "extra/"],
        );
        assert_eq!(made["name"], "Lights");
        assert_eq!(
            made["choice"],
            json!([
                {"id": "lamps", "name": "Lamps", "about": "Lit", "image": "art/one.png",
                 "default": "yes",
                 "values": [{"id": "yes", "name": "Yes"}, {"id": "no", "name": "No"}]},
                {"id": "glow", "name": "Glow", "default": "red", "values": [
                  {"id": "red", "name": "Red"}, {"id": "blue", "name": "Blue"},
                  {"id": "no", "name": "None"}]},
            ])
        );
        let options = made["option"].as_array().unwrap();
        let when: Vec<(&str, &Value)> = options
            .iter()
            .map(|option| (files(option)[0], &option["when"]))
            .collect();
        assert_eq!(
            when,
            [
                (
                    "lamps/0123456789abcdef.patch_0",
                    &json!([{"lamps": ["yes"]}, {"glow": ["blue"]}])
                ),
                (
                    "base/0123456789abcdef.patch_0",
                    &json!([{"glow": ["red", "blue"]}])
                ),
                (
                    "glow/red/0123456789abcdef.patch_0",
                    &json!([{"glow": ["red"]}])
                ),
                (
                    "glow/blue/0123456789abcdef.patch_0",
                    &json!([{"glow": ["blue"]}])
                ),
            ]
        );
        assert_eq!(
            made["notes"],
            json!(["not installed: 1 file not listed in manifest.json"])
        );
    }

    #[test]
    fn a_mod_of_one_part_asks_nothing() {
        let text =
            r#"{"Version": 1, "Name": "A", "Options": [{"Name": "A", "Include": ["Addon"]}]}"#;
        let one = made(text, &["Addon/"]);
        assert_eq!(files(&one), ["Addon/0123456789abcdef.patch_0"]);
        assert_eq!(one["files"][0]["to"], "game:data/0123456789abcdef.patch_0");
        assert_eq!(one.get("choice"), None);
        // Without options, the files beside the manifest.
        let whole = made(r#"{"Version": 1, "Name": "A"}"#, &[""]);
        assert_eq!(files(&whole), [PATCH]);
    }

    #[test]
    fn the_first_manifests_pick_one_folder() {
        let made = made(
            r#"{"Name": "A", "Options": ["Red", "Blue"]}"#,
            &["Red/", "Blue/"],
        );
        assert_eq!(made["choice"][0]["default"], "red");
        assert_eq!(made["choice"][0]["values"][1]["name"], "Blue");
        assert_eq!(made["option"][1]["when"], json!([{"variant": ["blue"]}]));
    }

    #[test]
    fn what_is_missing_is_told_and_another_manifest_left_alone() {
        let made = made(
            r#"{"Version": 1, "Options": [{"Name": "A", "Include": ["gone", "a"]}]}"#,
            &["a/"],
        );
        assert_eq!(
            made["notes"],
            json!(["the folder gone, listed in manifest.json, contains no mod files"])
        );
        let other = |_: &str| Some(&b"{}"[..]);
        assert_eq!(compile(&[MANIFEST, "a.dll"], &other), Ok(None));
        assert_eq!(compile(&[PATCH], &other), Ok(None));
    }
}
