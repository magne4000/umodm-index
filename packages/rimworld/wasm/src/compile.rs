//! The `about` format: a RimWorld mod, compiled to the Mod JSON umodm reads
//! (SPEC §12 `[[mod]]`).
//!
//! A mod is a folder with an `About/About.xml`. It lands in `Mods/`, in a
//! folder named by its packageId: the game keeps a mod's settings by the name
//! of its folder, so the settings stay when an update's archive names it
//! another way. An archive with several is one mod whose folders the user may
//! turn off; two folders with one packageId are variants of one mod.
//!
//! What the `About.xml` asks for becomes the mod's: another mod it needs is a
//! dependency, an expansion a need of the game's own files, and `loadAfter`
//! and `loadBefore` are order hints.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::about::{About, CORE, short_version};

/// The metadata the `mods_config` writer reads, by the member path of each
/// `About.xml`.
pub mod field {
    pub const PACKAGE_ID: &str = "PackageId";
    /// Set when the mod loads before the game's own content.
    pub const BEFORE_CORE: &str = "BeforeCore";
    /// The game's version, as `Version.txt` writes it.
    pub const GAME_VERSION: &str = "GameVersion";
}

/// The bytes of the artifact's file at a path, when `reads` matched it.
pub type Bytes<'a> = dyn Fn(&str) -> Option<&'a [u8]> + 'a;

/// Files that are the mod's author's, not the mod's.
const LEFT_OUT: [&str; 6] = [".git", ".github", ".vs", ".vscode", ".idea", "__MACOSX"];

/// A mod's folder in the archive.
struct Folder<'p> {
    /// Its path with a `/` at the end; empty at the archive's top.
    root: &'p str,
    /// Its `About.xml`.
    file: &'p str,
    about: About,
}

/// Compiles the artifact whose files are `paths`, for the game's version
/// `version` (`1.5.4104 rev435`), when an installation told it. `None`: no mod
/// folder, or an installer, which umodm reads itself.
pub fn compile(
    paths: &[&str],
    bytes: &Bytes<'_>,
    version: Option<&str>,
) -> Result<Option<Value>, String> {
    let installer = |path: &&str| path.to_lowercase().ends_with("fomod/moduleconfig.xml");
    if paths.iter().any(installer) {
        return Ok(None);
    }
    let game = version.and_then(short_version);
    let mut found: Vec<(&str, &str)> = paths
        .iter()
        .filter_map(|path| Some((about_folder(path)?, *path)))
        .collect();
    found.sort_by_key(|(root, _)| (root.matches('/').count(), *root));
    let mut folders: Vec<Folder<'_>> = Vec::new();
    for (root, file) in found {
        // A folder inside a mod's is that mod's own affair.
        if folders.iter().any(|folder| root.starts_with(folder.root)) {
            continue;
        }
        let read = bytes(file).ok_or_else(|| format!("{file} could not be read"))?;
        let about = About::read(read, game.as_deref()).map_err(|why| format!("{file}: {why}"))?;
        folders.push(Folder { root, file, about });
    }
    let Some(first) = folders.first() else {
        return Ok(None);
    };

    let own: BTreeSet<&str> = folders
        .iter()
        .map(|folder| folder.about.id.as_str())
        .collect();
    let mut out = Map::new();
    let alone = own.len() == 1;
    let name = if alone { first.about.name.as_str() } else { "" };
    out.insert("id".into(), json!(slug(name)));
    out.insert("name".into(), json!(name));

    let mut files = Vec::new();
    let mut choices = Vec::new();
    let mut options = Vec::new();
    let mut provides = Vec::new();
    for id in &own {
        let variants: Vec<&Folder<'_>> = folders
            .iter()
            .filter(|folder| folder.about.id == *id)
            .collect();
        let versions = variants
            .iter()
            .map(|folder| folder.about.version.as_deref());
        // Variants of two versions answer to the name alone.
        let mut versions: Vec<Option<&str>> = versions.collect();
        versions.dedup();
        provides.push(match versions[..] {
            [Some(version)] => format!("{id}@{version}"),
            _ => (*id).to_owned(),
        });
        if alone && variants.len() == 1 {
            files = placed(paths, variants[0]);
            continue;
        }
        let single = variants.len() == 1;
        let mut values = Vec::new();
        for folder in &variants {
            let path = folder.root.trim_end_matches('/');
            let value = if single { "yes" } else { path };
            let label = if single { "Yes" } else { path };
            values.push(json!({ "id": value, "name": label }));
            options.push(json!({
                "id": if path.is_empty() { *id } else { path },
                "files": placed(paths, folder),
                "when": [{ *id: [value] }],
            }));
        }
        if !alone {
            values.push(json!({ "id": "no", "name": "No" }));
        }
        choices.push(json!({
            "id": id,
            "name": variants[0].about.name,
            "default": values[0]["id"],
            "values": values,
        }));
    }
    out.insert("files".into(), Value::Array(files));

    let mut asks = Asks::default();
    let mut metadata = Map::new();
    let mut notes = Vec::new();
    for folder in &folders {
        let about = &folder.about;
        asks.of(about, &own);
        let mut fields = Map::new();
        fields.insert(field::PACKAGE_ID.into(), json!(about.id));
        if about.before.iter().any(|id| id == CORE) {
            fields.insert(field::BEFORE_CORE.into(), json!(1));
        }
        if let Some(version) = version {
            fields.insert(field::GAME_VERSION.into(), json!(version));
        }
        metadata.insert(folder.file.to_owned(), Value::Object(fields));
        if let Some(game) = &game
            && !about.supported.is_empty()
            && !about.supported.contains(game)
        {
            notes.push(format!(
                "{} is made for RimWorld {}. It may not work with {game}",
                about.name,
                about.supported.join(", ")
            ));
        }
    }
    notes.append(&mut asks.notes);
    let outside: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|path| !folders.iter().any(|folder| path.starts_with(folder.root)))
        .filter(|path| !is_doc(path) && !is_left_out(path))
        .collect();
    if let Some(path) = outside.first() {
        notes.push(match outside.len() - 1 {
            0 => format!("{path} was not installed because it is outside the mod's folder"),
            more => format!(
                "{path} and {more} more were not installed because they are outside the mod's \
                 folder"
            ),
        });
    }

    // Two copies of one mod never load together.
    let mut conflicts: Vec<String> = own.iter().map(|id| (*id).to_owned()).collect();
    conflicts.extend(asks.conflicts);
    out.insert("provides".into(), json!(provides));
    out.insert("depends".into(), json!(asks.depends));
    out.insert("conflicts".into(), json!(conflicts));
    out.insert("load_after".into(), json!(asks.after));
    out.insert("load_before".into(), json!(asks.before));
    if !asks.titles.is_empty() {
        out.insert("titles".into(), json!(asks.titles));
    }
    out.insert("notes".into(), json!(notes));
    out.insert("metadata".into(), Value::Object(metadata));
    out.insert("choice".into(), Value::Array(choices));
    out.insert("option".into(), Value::Array(options));
    out.insert("fact".into(), Value::Array(asks.facts));
    out.insert("need".into(), Value::Array(asks.needs));
    out.retain(|key, value| {
        matches!(key.as_str(), "id" | "name" | "files")
            || value.as_array().is_none_or(|list| !list.is_empty())
    });
    Ok(Some(Value::Object(out)))
}

/// What the folders' `About.xml`s ask for, all together.
#[derive(Default)]
struct Asks {
    depends: Vec<String>,
    conflicts: Vec<String>,
    after: Vec<String>,
    before: Vec<String>,
    /// What the `About.xml`s call the mods of `depends`.
    titles: BTreeMap<String, String>,
    facts: Vec<Value>,
    needs: Vec<Value>,
    notes: Vec<String>,
}

impl Asks {
    fn of(&mut self, about: &About, own: &BTreeSet<&str>) {
        for need in &about.needs {
            if need
                .ids
                .iter()
                .any(|id| id == CORE || own.contains(id.as_str()))
            {
                continue;
            }
            match &need.ids[..] {
                [id] if expansion(id).is_none() => {
                    push(&mut self.depends, id);
                    if need.name != *id {
                        self.titles.insert(id.clone(), need.name.clone());
                    }
                }
                // An expansion is the game's own folder, and a mod that others
                // may stand in for is any one of their folders.
                ids => {
                    let when: Vec<Value> = ids.iter().map(|id| self.present(id)).collect();
                    let need = json!({ "when": when, "note": need.name });
                    if !self.needs.contains(&need) {
                        self.needs.push(need);
                    }
                }
            }
        }
        for id in &about.incompatible {
            match expansion(id) {
                Some(expansion) => self.notes.push(format!(
                    "{} does not work with the {expansion} expansion",
                    about.name
                )),
                None if own.contains(id.as_str()) || id == CORE => {}
                None => push(&mut self.conflicts, id),
            }
        }
        // The game's own content always comes first of what umodm orders.
        let hint = |id: &&String| **id != CORE && expansion(id).is_none();
        for id in about.after.iter().filter(hint) {
            push(&mut self.after, id);
        }
        for id in about.before.iter().filter(hint) {
            push(&mut self.before, id);
        }
    }

    /// The term that holds while the mod or the expansion `id` is there.
    fn present(&mut self, id: &str) -> Value {
        let file = match expansion(id) {
            Some(expansion) => format!("game:Data/{expansion}/About/About.xml"),
            None => format!("game:Mods/{id}/About/About.xml"),
        };
        let fact = json!({ "id": format!("has {id}"), "file": file });
        if !self.facts.contains(&fact) {
            self.facts.push(fact);
        }
        json!({ format!("has {id}"): ["present"] })
    }
}

fn push(list: &mut Vec<String>, id: &str) {
    if !list.iter().any(|known| known == id) {
        list.push(id.to_owned());
    }
}

/// The expansion whose packageId is `id`, as its folder in `Data/` is named.
fn expansion(id: &str) -> Option<String> {
    let name = id.strip_prefix(CORE)?.strip_prefix('.')?;
    let mut letters = name.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

/// The folder whose `About/About.xml` is `path`.
fn about_folder(path: &str) -> Option<&str> {
    const FILE: &str = "about/about.xml";
    let at = path.len().checked_sub(FILE.len())?;
    let own = path.get(at..)?.eq_ignore_ascii_case(FILE);
    (own && (at == 0 || path.as_bytes()[at - 1] == b'/')).then(|| &path[..at])
}

/// The files of `folder`, each with where it lands.
fn placed(paths: &[&str], folder: &Folder<'_>) -> Vec<Value> {
    paths
        .iter()
        .filter(|path| !is_left_out(path))
        .filter_map(|path| {
            let rest = path.strip_prefix(folder.root)?;
            Some(json!({ "file": path, "to": format!("game:Mods/{}/{rest}", folder.about.id) }))
        })
        .collect()
}

fn is_left_out(path: &str) -> bool {
    path.split('/').any(|part| LEFT_OUT.contains(&part))
}

/// Whether a file beside the mods' folders is for people to read.
fn is_doc(path: &str) -> bool {
    let extension = path.rsplit_once('.').map(|(_, ext)| ext.to_lowercase());
    extension.is_some_and(|ext| {
        [
            "txt", "md", "pdf", "png", "jpg", "jpeg", "url", "html", "rtf",
        ]
        .contains(&ext.as_str())
    })
}

/// `text` as an id: lowercase ASCII letters and digits, every other run of
/// characters one `-`, none at either end.
fn slug(text: &str) -> String {
    let parts = text.split(|c: char| !c.is_ascii_alphanumeric());
    let parts: Vec<String> = parts
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    parts.join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about(id: &str, rest: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<ModMetaData><name>{id}'s</name>\
             <packageId>{id}</packageId>{rest}</ModMetaData>"
        )
    }

    fn run(files: &[(&str, String)], version: Option<&str>) -> Result<Option<Value>, String> {
        let paths: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
        compile(
            &paths,
            &|path| {
                let file = files.iter().find(|(own, _)| *own == path);
                file.map(|(_, text)| text.as_bytes())
            },
            version,
        )
    }

    const RULES: &str = "<supportedVersions><li>1.4</li><li>1.5</li></supportedVersions>\
        <modDependencies><li><packageId>Old.Lib</packageId></li></modDependencies>\
        <modDependenciesByVersion><v1.5><li><packageId>brrainz.Harmony</packageId>\
        <displayName>Harmony</displayName></li>\
        <li><packageId>Ludeon.RimWorld.Biotech</packageId><displayName>Biotech</displayName></li>\
        <li><packageId>a.races</packageId><displayName>Races</displayName>\
        <alternativePackageIds><li>a.races.dev</li></alternativePackageIds></li>\
        </v1.5></modDependenciesByVersion>\
        <loadAfter><li>Ludeon.RimWorld</li><li>UnlimitedHugs.HugsLib</li></loadAfter>\
        <incompatibleWith><li>Bad.Mod</li><li>ludeon.rimworld.royalty</li></incompatibleWith>";

    #[test]
    fn an_about_xml_says_what_the_mod_needs_for_the_games_version() {
        let files = [
            ("Mod-main/About/About.xml", about("Me.Mod", RULES)),
            ("Mod-main/.github/ci.yml", String::new()),
            ("Mod-main/Defs/a.xml", String::new()),
        ];
        let compiled = run(&files, Some("1.5.4104 rev435")).unwrap().unwrap();
        assert_eq!(compiled["provides"], json!(["me.mod"]));
        assert_eq!(compiled["depends"], json!(["brrainz.harmony"]));
        assert_eq!(compiled["titles"], json!({ "brrainz.harmony": "Harmony" }));
        assert_eq!(compiled["conflicts"], json!(["me.mod", "bad.mod"]));
        assert_eq!(compiled["load_after"], json!(["unlimitedhugs.hugslib"]));
        assert_eq!(
            compiled["fact"][0]["file"],
            "game:Data/Biotech/About/About.xml"
        );
        assert_eq!(
            compiled["need"][1],
            json!({ "when": [{ "has a.races": ["present"] }, { "has a.races.dev": ["present"] }],
                    "note": "Races" })
        );
        assert_eq!(
            compiled["files"],
            json!([
                { "file": "Mod-main/About/About.xml", "to": "game:Mods/me.mod/About/About.xml" },
                { "file": "Mod-main/Defs/a.xml", "to": "game:Mods/me.mod/Defs/a.xml" },
            ])
        );
        assert_eq!(compiled["notes"].as_array().unwrap().len(), 1);

        // Another version of the game, for which the mod says nothing of its own.
        let compiled = run(&files, Some("1.6.1")).unwrap().unwrap();
        assert_eq!(compiled["depends"], json!(["old.lib"]));
        let note = compiled["notes"][0].as_str().unwrap();
        assert!(note.contains("made for RimWorld 1.4, 1.5"), "{note}");
        // No installation yet: nothing to compare with.
        let compiled = run(&files, None).unwrap().unwrap();
        assert_eq!(compiled["depends"], json!(["old.lib"]));
    }

    #[test]
    fn several_folders_are_choices_and_one_packageid_twice_is_a_variant() {
        let inner = ("Pack/A/Inner/About/About.xml", about("x.inner", ""));
        let compiled = run(
            &[
                ("Pack/A/About/About.xml", about("x.a", "")),
                inner,
                ("Pack/B 1.4/About/About.xml", about("x.b", "")),
                ("Pack/B 1.5/About/About.xml", about("X.B", "")),
                ("Pack/tool.exe", String::new()),
            ],
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(compiled["files"], json!([]));
        assert_eq!(compiled["choice"][0]["id"], "x.a");
        assert_eq!(compiled["choice"][0]["default"], "yes");
        assert_eq!(compiled["choice"][1]["default"], "Pack/B 1.4");
        assert_eq!(compiled["choice"][1]["values"].as_array().unwrap().len(), 3);
        // The inner folder is the outer mod's.
        assert_eq!(compiled["option"][0]["files"].as_array().unwrap().len(), 2);
        assert!(compiled["notes"][0].as_str().unwrap().contains("tool.exe"));
    }

    #[test]
    fn what_cannot_load_is_refused_by_name() {
        let old = "<ModMetaData><name>Old</name></ModMetaData>".to_owned();
        let error = run(&[("About/About.xml", old)], None).unwrap_err();
        assert!(error.contains("packageId is missing"), "{error}");
        let broken = run(&[("About/About.xml", "<ModMetaData>".into())], None).unwrap_err();
        assert!(
            broken.starts_with("About/About.xml: invalid XML"),
            "{broken}"
        );
        assert!(
            run(&[("Defs/a.xml", String::new())], None)
                .unwrap()
                .is_none()
        );
        let installer = [
            ("About/About.xml", about("a.b", "")),
            ("fomod/ModuleConfig.xml", String::new()),
        ];
        assert!(run(&installer, None).unwrap().is_none());
    }
}
