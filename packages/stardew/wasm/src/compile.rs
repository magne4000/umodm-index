//! The `manifest` format: an archive of SMAPI mods, compiled to the Mod JSON
//! umodm reads (SPEC §12 `[[mod]]`).
//!
//! A mod is a folder with a `manifest.json`. It lands in `Mods/`, in a folder
//! named by its UniqueID: its `config.json` lies there, so the settings stay
//! when an update's archive names the folder another way. An archive with
//! several is one mod whose folders the user may turn off, and two folders
//! with one UniqueID are variants of one mod: SMAPI loads neither of two
//! copies.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::manifest::Manifest;

/// The bytes of the artifact's file at a path, when `reads` matched it.
pub type Bytes<'a> = dyn Fn(&str) -> Option<&'a [u8]> + 'a;

/// Folders and files that are the author's machine's, not the mod's.
const LEFT_OUT: [&str; 9] = [
    ".git",
    ".github",
    ".vs",
    ".vscode",
    ".idea",
    "__MACOSX",
    ".DS_Store",
    "Thumbs.db",
    "desktop.ini",
];

/// What SMAPI's own release has beside its archives.
const INSTALLERS: [&str; 3] = [
    "install on Windows.bat",
    "install on Linux.sh",
    "install on macOS.command",
];

/// A mod's folder in the archive.
struct Folder<'p> {
    /// Its path with a `/` at the end; empty at the archive's top.
    root: &'p str,
    manifest: Manifest,
}

/// Compiles the artifact whose files are `paths`. `None`: no mod folder, or an
/// installer, which umodm reads itself.
pub fn compile(paths: &[&str], bytes: &Bytes<'_>) -> Result<Option<Value>, String> {
    if paths
        .iter()
        .any(|path| INSTALLERS.contains(&path.rsplit('/').next().unwrap_or(path)))
    {
        return Err(
            "this is SMAPI, the loader, and no mod: umodm installs it by itself with the first \
             mod"
            .to_owned(),
        );
    }
    let installer = |path: &&str| path.to_lowercase().ends_with("fomod/moduleconfig.xml");
    if paths.iter().any(installer) {
        return Ok(None);
    }
    let mut found: Vec<(&str, &str)> = paths
        .iter()
        .filter(|path| !is_left_out(path))
        .filter_map(|path| Some((mod_folder(path)?, *path)))
        .collect();
    found.sort_by_key(|(root, _)| (root.matches('/').count(), *root));
    let mut folders: Vec<Folder<'_>> = Vec::new();
    for (root, file) in found {
        // A folder inside a mod's is that mod's own affair.
        if folders.iter().any(|folder| root.starts_with(folder.root)) {
            continue;
        }
        let read = bytes(file).ok_or_else(|| format!("{file} was not read"))?;
        let manifest = Manifest::read(read).map_err(|why| format!("{file}: {why}"))?;
        folders.push(Folder { root, manifest });
    }
    let Some(first) = folders.first() else {
        return Ok(None);
    };

    let own: BTreeSet<&str> = folders
        .iter()
        .map(|folder| folder.manifest.id.as_str())
        .collect();
    let alone = own.len() == 1;
    let name = if alone {
        first.manifest.name.as_str()
    } else {
        ""
    };
    let mut files = Vec::new();
    let mut choices = Vec::new();
    let mut options = Vec::new();
    let mut provides = Vec::new();
    let mut depends: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for id in &own {
        let variants: Vec<&Folder<'_>> = folders
            .iter()
            .filter(|folder| folder.manifest.id == *id)
            .collect();
        let mut versions: Vec<Option<&str>> = variants
            .iter()
            .map(|folder| folder.manifest.version.as_deref())
            .collect();
        // Variants of two versions answer to the name alone.
        versions.dedup();
        provides.push(match versions[..] {
            [Some(version)] => format!("{id}@{version}"),
            _ => (*id).to_owned(),
        });
        let single = variants.len() == 1;
        if alone && single {
            files = placed(paths, variants[0]);
            continue;
        }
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
            "name": variants[0].manifest.name,
            "default": values[0]["id"],
            "values": values,
        }));
    }
    for folder in &folders {
        let manifest = &folder.manifest;
        if let Some(page) = manifest.nexus {
            push(&mut provides, format!("nexus/{page}"));
        }
        for need in &manifest.needs {
            if !own.contains(need.id.as_str()) {
                push(
                    &mut depends,
                    match &need.at_least {
                        Some(version) => format!("{}@>={version}", need.id),
                        None => need.id.clone(),
                    },
                );
            }
        }
        if let Some(game) = &manifest.game {
            push(
                &mut notes,
                format!(
                    "{} needs Stardew Valley {game} or later: SMAPI skips it in an older one",
                    manifest.name
                ),
            );
        }
    }
    let outside: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|path| !folders.iter().any(|folder| path.starts_with(folder.root)))
        .filter(|path| !is_doc(path) && !is_left_out(path))
        .collect();
    if let Some(path) = outside.first() {
        notes.push(match outside.len() - 1 {
            0 => format!("{path} lies outside a mod's folder: left out"),
            more => format!("{path} and {more} more files lie outside a mod's folder: left out"),
        });
    }

    let mut out = Map::new();
    out.insert("id".into(), json!(slug(name)));
    out.insert("name".into(), json!(name));
    out.insert("files".into(), Value::Array(files));
    out.insert("provides".into(), json!(provides));
    out.insert("depends".into(), json!(depends));
    // SMAPI loads neither of two copies of one mod.
    out.insert("conflicts".into(), json!(own));
    out.insert("notes".into(), json!(notes));
    out.insert("choice".into(), Value::Array(choices));
    out.insert("option".into(), Value::Array(options));
    out.retain(|key, value| {
        matches!(key.as_str(), "id" | "name" | "files")
            || value.as_array().is_none_or(|list| !list.is_empty())
    });
    Ok(Some(Value::Object(out)))
}

fn push(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// The folder whose `manifest.json` is `path`.
fn mod_folder(path: &str) -> Option<&str> {
    const FILE: &str = "manifest.json";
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
            let to = format!("game:Mods/{}/{rest}", folder.manifest.written);
            Some(json!({ "file": path, "to": to }))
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
            "txt", "md", "pdf", "png", "jpg", "jpeg", "url", "html", "rtf", "docx",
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

    fn manifest(id: &str, rest: &str) -> String {
        format!("{{ \"Name\": \"{id}'s\", \"UniqueID\": \"{id}\", \"Version\": \"1.0.0\"{rest} }}")
    }

    fn run(files: &[(&str, String)]) -> Result<Option<Value>, String> {
        let paths: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
        compile(&paths, &|path| {
            let file = files.iter().find(|(own, _)| *own == path);
            file.map(|(_, text)| text.as_bytes())
        })
    }

    #[test]
    fn a_mod_and_its_pack_come_together_and_ask_for_what_lies_elsewhere() {
        let compiled = run(&[
            ("Farm/Code/manifest.json", manifest("Me.Farm", "")),
            ("Farm/Code/assets/manifest.json", "not read".into()),
            ("Farm/Code/.DS_Store", String::new()),
            (
                "Farm/[CP] Farm/manifest.json",
                manifest(
                    "Me.FarmCP",
                    ", \"ContentPackFor\": { \"UniqueID\": \"Pathoschild.ContentPatcher\", \
                     \"MinimumVersion\": \"2.0.0\" }, \"Dependencies\": [{ \"UniqueID\": \
                     \"me.farm\" }], \"UpdateKeys\": [\"Nexus:12\"]",
                ),
            ),
            ("Farm/readme.txt", String::new()),
            ("Farm/patch.xnb", String::new()),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(
            compiled["provides"],
            json!(["me.farm@1.0.0", "me.farmcp@1.0.0", "nexus/12"])
        );
        assert_eq!(
            compiled["depends"],
            json!(["pathoschild.contentpatcher@>=2.0.0"])
        );
        assert_eq!(compiled["choice"][0]["default"], "yes");
        assert_eq!(
            compiled["option"][0]["files"],
            json!([
                { "file": "Farm/Code/manifest.json", "to": "game:Mods/Me.Farm/manifest.json" },
                { "file": "Farm/Code/assets/manifest.json",
                  "to": "game:Mods/Me.Farm/assets/manifest.json" },
            ])
        );
        let notes = compiled["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].as_str().unwrap().contains("patch.xnb"));
    }

    #[test]
    fn two_folders_with_one_id_are_variants() {
        let compiled = run(&[
            ("Big/manifest.json", manifest("a.b", "")),
            ("Small/manifest.json", manifest("A.B", "")),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(compiled["files"], json!([]));
        assert_eq!(compiled["choice"][0]["default"], "Big");
        assert_eq!(compiled["choice"][0]["values"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn what_is_no_mod_is_told_apart() {
        assert!(run(&[("Content/a.xnb", String::new())]).unwrap().is_none());
        let smapi = run(&[("SMAPI 4/install on Windows.bat", String::new())]).unwrap_err();
        assert!(smapi.contains("the loader"), "{smapi}");
        let broken = run(&[("A/manifest.json", "{".into())]).unwrap_err();
        assert!(
            broken.starts_with("A/manifest.json: it is not JSON"),
            "{broken}"
        );
        let installer = [
            ("manifest.json", manifest("a.b", "")),
            ("fomod/ModuleConfig.xml", String::new()),
        ];
        assert!(run(&installer).unwrap().is_none());
    }
}
