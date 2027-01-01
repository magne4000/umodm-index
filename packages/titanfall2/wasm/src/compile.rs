//! The `mod` format: a mod for Northstar, compiled to the Mod JSON umodm reads
//! (SPEC §12 `[[mod]]`).
//!
//! Northstar loads each folder in its `mods/` that holds a `mod.json`, a *part*
//! here, and the libraries in its `plugins/`. Authors pack them in many ways: the
//! parts in `mods/`, as Thunderstore's packages have them, in `mod/`, side by side at
//! the top, or a part alone whose `mod.json` is the archive's own. Each goes where
//! Northstar finds it. An archive with several is one mod whose parts the user may
//! turn off.
//!
//! Northstar goes by the `Name` a `mod.json` gives, and loads none of several with
//! one name. Parts of one archive that share theirs each get their own.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::json::read;

/// The bytes of the artifact's file at a path, when `reads` matched it.
pub type Bytes<'a> = dyn Fn(&str) -> Option<&'a [u8]> + 'a;

/// The game's id, before the names Northstar knows mods by.
const GAME: &str = "titanfall2";

/// Where Northstar loads parts and plugins from.
const MODS: &str = "game:R2Northstar/mods";
const PLUGINS: &str = "game:R2Northstar/plugins";

/// The field of a `mod.json` that says where Northstar's own list of mods tells
/// whether the part is on, as a JSON Pointer.
pub const ON: &str = "On";

/// Northstar's own parts: one of the same name keeps both from loading.
const OWN: [&str; 3] = [
    "Northstar.Client",
    "Northstar.Custom",
    "Northstar.CustomServers",
];

/// The part Northstar leaves out by name since it does the same itself.
const BUILT_IN: &str = "Mod Settings";

/// The plugins Northstar comes with, which mods bring older ones of.
const OWN_PLUGINS: [&str; 3] = ["discordrpc.dll", "ranim.dll", "serialized_io.dll"];

/// The folders of a part that Northstar reads: what lies in one is no other part.
const FOLDERS: [&str; 7] = [
    "audio",
    "keyvalues",
    "media",
    "mod",
    "paks",
    "plugins",
    "vpk",
];

/// What systems leave in an archive, beside the files whose names start with a dot.
const LEFT_OUT: [&str; 3] = ["__macosx", "desktop.ini", "thumbs.db"];

/// What a package of Thunderstore has for its page, whatever the extension.
const PAGE: [&str; 6] = [
    "manifest",
    "icon",
    "readme",
    "changelog",
    "license",
    "licence",
];

/// How sure it is that an author means a folder for Northstar's `mods/`, the surest
/// first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    /// It is in `mods/`, at the archive's top.
    Mods,
    /// It is in a `mods/` somewhere.
    Deeper,
    /// It is anywhere else.
    Elsewhere,
}

/// What Northstar would not load, and why.
type Bad = (String, &'static str);

/// A folder Northstar loads.
#[derive(Debug)]
struct Part<'p> {
    /// Its path with a `/` at the end, empty at the archive's top.
    root: &'p str,
    file: &'p str,
    place: Place,
    name: String,
    version: String,
}

impl<'p> Part<'p> {
    /// Its own name as a folder.
    fn folder(&self) -> &'p str {
        last(self.root.trim_end_matches('/'))
    }
}

/// Compiles the artifact whose files are `paths`. `None`: nothing but a page, or an
/// installer, which umodm reads itself.
pub fn compile(paths: &[&str], bytes: &Bytes<'_>) -> Result<Option<Value>, String> {
    let installer = |path: &&str| path.to_lowercase().ends_with("fomod/moduleconfig.xml");
    if paths.iter().any(installer) {
        return Ok(None);
    }
    let files: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|path| !is_left_out(path))
        .collect();
    let manifest = bytes("manifest.json").and_then(read);
    let package = manifest.as_ref().and_then(|own| own["name"].as_str());

    let (parts, roots, bad) = parts(&files, bytes);
    let plugins = plugins(&files, &parts);
    if parts.is_empty() && plugins.is_empty() {
        let holds = files
            .iter()
            .any(|path| !is_page(last(path)) && !is_doc(path));
        return match (bad.first(), holds) {
            (Some((_, why)), _) => Err(format!("it {why}")),
            (None, true) => Err(match files.iter().find(|path| is_archive(path)) {
                Some(inner) => format!("it has an archive inside: unpack it, and add {inner}"),
                None => "it has no mod.json, so Northstar cannot load it".into(),
            }),
            (None, false) => Ok(None),
        };
    }
    let bad = bad
        .iter()
        .map(|(what, why)| format!("not installed: {what}, which {why}"));
    let notes: Vec<String> = bad.chain(left(&files, &roots, &plugins)).collect();

    let name = match (package, &parts[..]) {
        (Some(package), _) => package.replace('_', " "),
        (None, [part]) => part.name.clone(),
        (None, _) => String::new(),
    };
    let mut installed: Vec<Value> = Vec::new();
    for (path, rest) in &plugins {
        installed.push(json!({ "file": path, "to": format!("{PLUGINS}/{rest}") }));
    }
    let mut choices = Vec::new();
    let mut options = Vec::new();
    let mut patches = Vec::new();
    let mut provides = Vec::new();
    let mut metadata = Map::new();
    // What lies outside `mods/`, in an archive that has one, its author leaves to the
    // player.
    let sorted = parts.iter().any(|part| part.place == Place::Mods);
    let labels = labels(&parts);
    for (part, label) in parts.iter().zip(&labels) {
        let alone = parts.len() == 1;
        let folder = match alone {
            true => format!("{MODS}/{{folder}}"),
            false => format!("{MODS}/{{folder}}.{label}"),
        };
        let own = files.iter().filter(|path| {
            let within = path.strip_prefix(part.root);
            within.is_some_and(|rest| part.root.is_empty().then(|| is_page(rest)) != Some(true))
                && owner(&roots, path) == Some(part.root)
                && !plugins.iter().any(|(plugin, _)| plugin == *path)
        });
        let placed = own.map(|path| {
            let rest = &path[part.root.len()..];
            json!({ "file": path, "to": format!("{folder}/{rest}") })
        });
        let shared = parts.iter().filter(|other| other.name == part.name).count() > 1;
        let known = match (shared, package) {
            (false, _) => part.name.clone(),
            (true, Some(package)) => format!("{} ({package}, {label})", part.name),
            (true, None) => format!("{} ({label})", part.name),
        };
        provides.push(provided(&known, &part.version));
        metadata.insert(
            part.file.to_owned(),
            json!({ ON: format!("/{}/{}", token(&known), token(&part.version)) }),
        );
        let when = json!([{ label: ["yes"] }]);
        if shared {
            let name = json!({ "op": "replace", "path": "/Name", "value": known });
            patches.push(json!({
                "member": part.file,
                "target": format!("{folder}/{}", last(part.file)),
                "op": "json_patch",
                "expr": name.to_string(),
                "when": when,
            }));
        }
        if alone {
            installed.extend(placed);
            continue;
        }
        let on = !sorted || part.place != Place::Elsewhere;
        choices.push(json!({
            "id": label,
            "name": if shared { format!("{} ({label})", part.name) } else { part.name.clone() },
            "default": if on { "yes" } else { "no" },
            "values": [{ "id": "yes", "name": "Yes" }, { "id": "no", "name": "No" }],
        }));
        options.push(json!({
            "id": label,
            "files": placed.collect::<Vec<_>>(),
            "when": when,
        }));
    }

    let mut out = Map::new();
    out.insert("id".into(), json!(""));
    out.insert("name".into(), json!(name));
    out.insert("files".into(), json!(installed));
    out.insert("provides".into(), json!(provides));
    let depends = manifest.as_ref().map(needed).unwrap_or_default();
    out.insert("depends".into(), json!(depends));
    // The user may turn a part off for another mod's.
    let conflicts: Vec<String> = match &parts[..] {
        [part] => vec![known_as(&part.name)],
        _ => Vec::new(),
    };
    out.insert("conflicts".into(), json!(conflicts));
    out.insert("notes".into(), json!(notes));
    out.insert("metadata".into(), Value::Object(metadata));
    out.insert("choice".into(), json!(choices));
    out.insert("option".into(), json!(options));
    out.insert("patch".into(), json!(patches));
    out.retain(|key, value| {
        matches!(key.as_str(), "id" | "name" | "files")
            || value.as_array().is_none_or(|list| !list.is_empty())
    });
    Ok(Some(Value::Object(out)))
}

/// The parts among `files`, and the folder of each `mod.json`, those of no part
/// included; and those Northstar would not load, each with why.
fn parts<'p>(files: &[&'p str], bytes: &Bytes<'_>) -> (Vec<Part<'p>>, Vec<&'p str>, Vec<Bad>) {
    let mut found: Vec<(&str, &str)> = files
        .iter()
        .filter(|path| last(path).eq_ignore_ascii_case("mod.json"))
        .map(|path| (&path[..path.len() - last(path).len()], *path))
        .collect();
    found.sort_by_key(|(root, _)| (root.matches('/').count(), *root));
    let mut roots: Vec<&str> = Vec::new();
    let mut parts: Vec<Part<'p>> = Vec::new();
    let mut bad = Vec::new();
    for (root, file) in found {
        let in_plugins = root
            .split('/')
            .any(|part| part.eq_ignore_ascii_case("plugins"));
        let within = roots.iter().any(|own| {
            let rest = root.strip_prefix(own).unwrap_or_default();
            let first = rest.split('/').next().unwrap_or_default().to_lowercase();
            FOLDERS.contains(&first.as_str())
        });
        if in_plugins || within || roots.contains(&root) {
            continue;
        }
        roots.push(root);
        let said = bytes(file).and_then(read);
        let text = |key: &str| said.as_ref().and_then(|own| own.get(key)?.as_str());
        let Some(name) = text("Name") else {
            bad.push((root.to_owned(), "has a mod.json that Northstar cannot read"));
            continue;
        };
        if OWN.contains(&name) {
            bad.push((name.to_owned(), "replaces a part of Northstar"));
            continue;
        }
        if name == BUILT_IN {
            bad.push((name.to_owned(), "is built into Northstar"));
            continue;
        }
        parts.push(Part {
            root,
            file,
            place: place(root),
            name: name.to_owned(),
            version: text("Version").unwrap_or("0.0.0").to_owned(),
        });
    }
    // Some archives have a part twice, as its author works on it and as it installs.
    let mut best: BTreeMap<String, Place> = BTreeMap::new();
    for part in &parts {
        let own = best.entry(part.name.clone()).or_insert(part.place);
        *own = part.place.min(*own);
    }
    parts.retain(|part| best[&part.name] == part.place);
    (parts, roots, bad)
}

/// Where the folder `root` is.
fn place(root: &str) -> Place {
    let parts: Vec<&str> = root.trim_end_matches('/').split('/').collect();
    match &parts[..] {
        [above, _] if above.eq_ignore_ascii_case("mods") => Place::Mods,
        [.., above, _] if above.eq_ignore_ascii_case("mods") => Place::Deeper,
        _ => Place::Elsewhere,
    }
}

/// Which of `roots` the file at `path` is in, the deepest.
fn owner<'p>(roots: &[&'p str], path: &str) -> Option<&'p str> {
    let within = roots.iter().filter(|root| path.starts_with(**root));
    within.max_by_key(|root| root.len()).copied()
}

/// The files of plugins among `files`, each with its path in Northstar's folder of
/// them: those in `plugins/` at the archive's top, or beside the `mods/` of one of
/// `parts`.
fn plugins<'p>(files: &[&'p str], parts: &[Part<'p>]) -> Vec<(&'p str, &'p str)> {
    let mut tops = BTreeSet::from([""]);
    for part in parts.iter().filter(|part| part.place != Place::Elsewhere) {
        let mods = &part.root[..part.root.len() - part.folder().len() - 1];
        tops.insert(&mods[..mods.len() - "mods/".len()]);
    }
    let mut found = Vec::new();
    for top in tops {
        let within = |path: &'p str| {
            let (folder, rest) = path.strip_prefix(top)?.split_once('/')?;
            folder
                .eq_ignore_ascii_case("plugins")
                .then_some((path, rest))
        };
        let own: Vec<(&str, &str)> = files.iter().filter_map(|path| within(path)).collect();
        let loads = |rest: &str| !rest.contains('/') && has_extension(rest, "dll");
        if own.iter().any(|(_, rest)| loads(rest)) {
            let theirs = |rest: &str| OWN_PLUGINS.contains(&rest.to_lowercase().as_str());
            found.extend(own.into_iter().filter(|(_, rest)| !theirs(rest)));
        }
    }
    found
}

/// What tells each of `parts` from the others, as a part of a folder's name: its own
/// folder's where every system's code page has it, as Northstar does not find a folder
/// that the player's has not.
fn labels(parts: &[Part<'_>]) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for (at, part) in parts.iter().enumerate() {
        let clean = |c: char| match c {
            '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*' | '{' | '}' => '_',
            c => c,
        };
        let own = part.folder();
        let plain = own.bytes().all(|byte| (b' '..=b'~').contains(&byte));
        let own: String = own.chars().map(clean).collect();
        let own = own.trim().trim_end_matches(['.', ' ']);
        let mut label = match own.is_empty() || !plain {
            true => (at + 1).to_string(),
            false => own.to_owned(),
        };
        let taken = |label: &String| labels.iter().any(|own| own.eq_ignore_ascii_case(label));
        while taken(&label) {
            label = format!("{label}-{}", at + 1);
        }
        labels.push(label);
    }
    labels
}

/// The mods the page of a package asks for, as umodm names those of Thunderstore.
fn needed(manifest: &Value) -> Vec<String> {
    let listed = manifest["dependencies"].as_array().into_iter().flatten();
    let named = listed.filter_map(|text| text.as_str()?.rsplit_once('-'));
    let named = named.filter(|(name, version)| name.contains('-') && is_version(version));
    named
        .map(|(name, version)| format!("thunderstore/{name}@>={version}"))
        .collect()
}

/// What is not installed of `files`, for people.
fn left(files: &[&str], roots: &[&str], plugins: &[(&str, &str)]) -> Option<String> {
    let mut left = files.iter().filter(|path| {
        owner(roots, path).is_none()
            && !plugins.iter().any(|(plugin, _)| plugin == *path)
            && !is_page(last(path))
            && !is_doc(path)
            && !OWN_PLUGINS.contains(&last(path).to_lowercase().as_str())
    });
    let first = left.next()?;
    Some(match left.count() {
        0 => format!("not installed: {first}"),
        1 => format!("not installed: {first} and 1 other file"),
        more => format!("not installed: {first} and {more} other files"),
    })
}

/// The name mods know a part by, with its version where umodm reads it.
fn provided(name: &str, version: &str) -> String {
    match is_version(version) {
        true => format!("{}@{version}", known_as(name)),
        false => known_as(name),
    }
}

/// `name` as umodm knows it: one without spaces, `@` or a `[` in front (SPEC §12
/// `provides`), those written as an address has them.
fn known_as(name: &str) -> String {
    let mut out = format!("{GAME}/");
    for c in name.chars() {
        if c.is_whitespace() || matches!(c, '@' | '%') {
            let mut bytes = [0; 4];
            for byte in c.encode_utf8(&mut bytes).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `key` as a part of a JSON Pointer.
fn token(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// Whether umodm reads `text` as a version (SPEC §12), of numbers alone.
fn is_version(text: &str) -> bool {
    text.split('.').all(|part| part.parse::<u64>().is_ok())
}

fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn has_extension(path: &str, extension: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, own)| own.eq_ignore_ascii_case(extension))
}

fn is_archive(path: &str) -> bool {
    ["7z", "rar", "zip"]
        .iter()
        .any(|own| has_extension(path, own))
}

fn is_left_out(path: &str) -> bool {
    path.split('/')
        .any(|part| part.starts_with('.') || LEFT_OUT.contains(&part.to_lowercase().as_str()))
}

/// Whether the file at `path` is one the page of its package shows.
fn is_page(path: &str) -> bool {
    let stem = path.split('.').next().unwrap_or(path);
    PAGE.iter().any(|page| page.eq_ignore_ascii_case(stem))
}

/// Whether a file beside the parts is for people to read.
fn is_doc(path: &str) -> bool {
    const DOCS: [&str; 11] = [
        "txt", "md", "pdf", "png", "jpg", "jpeg", "gif", "webp", "url", "html", "rtf",
    ];
    DOCS.iter().any(|own| has_extension(path, own))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::compile;

    /// What the format makes of an archive with `files`, each `mod.json` of
    /// which says `name@version`.
    fn read(files: &[&str]) -> Result<Option<Value>, String> {
        let mut paths = Vec::new();
        let mut said: Vec<(String, String)> = Vec::new();
        for file in files {
            let (path, text) = file.split_once(" = ").unwrap_or((file, ""));
            let text = match text.split_once('@') {
                Some((name, version)) => json!({ "Name": name, "Version": version }).to_string(),
                None => text.to_owned(),
            };
            paths.push(path);
            said.push((path.to_owned(), text));
        }
        paths.sort_unstable();
        let bytes = |path: &str| {
            let file = said.iter().find(|(own, _)| own == path);
            file.map(|(_, text)| text.as_bytes())
        };
        compile(&paths, &bytes)
    }

    fn made(files: &[&str]) -> Value {
        read(files).unwrap().unwrap()
    }

    /// Where each of `files` goes, without what all of them start with.
    fn placed(files: &Value) -> Vec<String> {
        let files = files.as_array().unwrap().iter();
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let to = |file: &Value| text(&file["to"]).replace("game:R2Northstar/", "");
        files
            .map(|file| format!("{} > {}", text(&file["file"]), to(file)))
            .collect()
    }

    const PAGE: &str = r#"manifest.json = {"name": "Bright_Lamps", "version_number": "1.2.0",
        "dependencies": ["northstar-Northstar-1.31.0", "Bob-Light_Kit-2.0.1"]}"#;

    #[test]
    fn a_package_with_one_part() {
        let said = made(&[
            PAGE,
            "icon.png",
            "README.md",
            "mods/Bob.Lamps/mod.json = Bob's Lamps@1.2",
            "mods/Bob.Lamps/mod/scripts/lamps.nut",
            "mods/Bob.Lamps/.gitignore",
        ]);
        assert_eq!(said["name"], "Bright Lamps");
        assert_eq!(
            placed(&said["files"]),
            [
                "mods/Bob.Lamps/mod.json > mods/{folder}/mod.json",
                "mods/Bob.Lamps/mod/scripts/lamps.nut > mods/{folder}/mod/scripts/lamps.nut",
            ]
        );
        assert_eq!(said["provides"], json!(["titanfall2/Bob's%20Lamps@1.2"]));
        assert_eq!(said["conflicts"], json!(["titanfall2/Bob's%20Lamps"]));
        let needs = [
            "thunderstore/northstar-Northstar@>=1.31.0",
            "thunderstore/Bob-Light_Kit@>=2.0.1",
        ];
        assert_eq!(said["depends"], json!(needs));
        let on = json!({ "mods/Bob.Lamps/mod.json": { "On": "/Bob's Lamps/1.2" } });
        assert_eq!(said["metadata"], on);
        assert!(said.get("choice").is_none() && said.get("patch").is_none());
        assert!(said.get("notes").is_none());
    }

    #[test]
    fn a_part_goes_where_northstar_finds_it_wherever_it_was() {
        for (root, more) in [
            ("", ""),
            ("Lamps/", ""),
            ("mods/", ""),
            ("Mods/Lamps/", ""),
            ("mods/mods/Lamps/", ""),
            ("R2Northstar/mods/Lamps/", ""),
            // Its author's copy beside it is not another part.
            ("packed/mods/Lamps/", "mod.json = Lamps@1.0.0"),
        ] {
            let own = [
                format!("{root}mod.json = Lamps@1.0.0"),
                format!("{root}paks/lamps.rpak"),
            ];
            let mut files = vec!["icon.png", &*own[0], &*own[1]];
            files.extend(Some(more).filter(|more| !more.is_empty()));
            let said = made(&files);
            assert_eq!(
                placed(&said["files"]),
                [
                    format!("{root}mod.json > mods/{{folder}}/mod.json"),
                    format!("{root}paks/lamps.rpak > mods/{{folder}}/paks/lamps.rpak"),
                ],
                "{root}"
            );
        }
    }

    #[test]
    fn several_parts_are_the_users_to_turn_off() {
        let said = made(&[
            "mods/Lamps/mod.json = Lamps@1.0.0",
            "mods/Maps/mod.json = Maps@1.0.0",
            // What is in a folder Northstar reads is no part.
            "mods/Maps/audio/a/mod.json = Other@1.0.0",
            "extra/Client/mod.json = Client@1.0.0",
        ]);
        let choices: Vec<(&str, &str)> = said["choice"]
            .as_array()
            .unwrap()
            .iter()
            .map(|own| {
                (
                    own["name"].as_str().unwrap(),
                    own["default"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            choices,
            [("Client", "no"), ("Lamps", "yes"), ("Maps", "yes")]
        );
        assert_eq!(said["option"][2]["when"], json!([{ "Maps": ["yes"] }]));
        assert_eq!(
            placed(&said["option"][2]["files"]),
            [
                "mods/Maps/audio/a/mod.json > mods/{folder}.Maps/audio/a/mod.json",
                "mods/Maps/mod.json > mods/{folder}.Maps/mod.json",
            ]
        );
        assert!(said.get("conflicts").is_none());
    }

    #[test]
    fn parts_of_one_name_each_get_their_own() {
        let said = made(&[
            r#"manifest.json = {"name": "Lasso"}"#,
            "mod/Red/mod.json = Lasso/x@1.0.0",
            "mod/\u{7ea2}/mod.json = Lasso/x@1.0.0",
        ]);
        let on = json!({
            "mod/Red/mod.json": { "On": "/Lasso~1x (Lasso, Red)/1.0.0" },
            "mod/\u{7ea2}/mod.json": { "On": "/Lasso~1x (Lasso, 2)/1.0.0" },
        });
        assert_eq!(said["metadata"], on);
        let patch = &said["patch"][1];
        assert_eq!(patch["target"], "game:R2Northstar/mods/{folder}.2/mod.json");
        assert_eq!(patch["when"], json!([{ "2": ["yes"] }]));
        let expr: Value = serde_json::from_str(patch["expr"].as_str().unwrap()).unwrap();
        let want = json!({ "op": "replace", "path": "/Name", "value": "Lasso/x (Lasso, 2)" });
        assert_eq!(expr, want);
    }

    #[test]
    fn plugins_go_beside_the_mods() {
        let said = made(&[
            "mods/Bots/mod.json = Bots@1.0.0",
            "plugins/bots.dll",
            "plugins/lib/more.dll",
            // Northstar comes with its own.
            "plugins/ranim.dll",
            "winmm.dll",
        ]);
        assert_eq!(
            placed(&said["files"]),
            [
                "plugins/bots.dll > plugins/bots.dll",
                "plugins/lib/more.dll > plugins/lib/more.dll",
                "mods/Bots/mod.json > mods/{folder}/mod.json",
            ]
        );
        assert_eq!(said["notes"], json!(["not installed: winmm.dll"]));
        let alone = made(&["plugins/fov.dll", "icon.png"]);
        assert_eq!(
            placed(&alone["files"]),
            ["plugins/fov.dll > plugins/fov.dll"]
        );
    }

    #[test]
    fn what_northstar_does_not_load_is_refused() {
        for (files, why) in [
            (
                vec!["mods/Lamps/paks/a.rpak"],
                "it has no mod.json, so Northstar cannot load it",
            ),
            (
                vec!["mods/Lamps/mod.json = { \"Name\": \"A\" \"B\" }"],
                "it has a mod.json that Northstar cannot read",
            ),
            (
                vec!["mods/red lamps.zip", "mods/readme.txt"],
                "it has an archive inside: unpack it, and add mods/red lamps.zip",
            ),
            (
                vec!["mods/Client/mod.json = Northstar.Client@1.0.0"],
                "it replaces a part of Northstar",
            ),
            (
                vec!["mods/MS/mod.json = Mod Settings@1.0.0"],
                "it is built into Northstar",
            ),
        ] {
            assert_eq!(read(&files), Err(why.into()));
        }
        // A page alone, and an installer umodm reads.
        assert_eq!(read(&[PAGE, "icon.png", "README.md"]), Ok(None));
        let installer = ["fomod/ModuleConfig.xml", "mods/A/mod.json = A@1.0.0"];
        assert_eq!(read(&installer), Ok(None));
    }
}
