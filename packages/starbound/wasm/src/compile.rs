//! The `mod` format: a Starbound mod, compiled to the Mod JSON umodm reads
//! (SPEC §12 `[[mod]]`).
//!
//! What the game loads is each pack and each folder in `mods/`, an *asset
//! source*. One lands there under the name other mods know it by, since many
//! packs are called `contents.pak`. An archive with several is one mod whose
//! sources the user may turn off; two of one name are variants of one mod.
//!
//! A source the mod `requires` is a dependency: without it, the game stops as it
//! starts. One it `includes` is an order hint. A mod with parts that only
//! OpenStarbound runs, and that does without them, says so with `better_with`.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::metadata::{self, Metadata};
use crate::pak::{self, Pack, Range};

/// The metadata the plane's order reads, by the member path of each pack and of
/// each folder's `_metadata`.
pub mod field {
    pub const PRIORITY: &str = "Priority";
    pub const NAME: &str = "Name";
}

/// The bytes of the artifact's file at a path, when `reads` matched it.
pub type Bytes<'a> = dyn Fn(&str) -> Option<&'a [u8]> + 'a;

/// The game's own name for its files, which every mod may ask for.
const BASE: &str = "base";

/// The name mods know OpenStarbound by, another program that plays the game
/// (`games/starbound.toml`).
const OPEN: &str = "opensb_base";

/// Sources that belong to another build of the game, by the name mods ask for
/// them, with what people call that build.
const ENGINES: [(&str, &str); 2] = [(OPEN, "OpenStarbound"), ("xSBassets", "xStarbound")];

/// The files that say what a folder is, the first the game looks for first.
const SAYS: [&str; 2] = ["_metadata", ".metadata"];

/// What said it before Starbound 1.0.
const OLD: &str = ".modinfo";

/// Files that are the mod's author's, not the mod's.
const LEFT_OUT: [&str; 6] = [".git", ".github", ".vs", ".vscode", ".idea", "__MACOSX"];

/// The folders of the game's files, by which a folder of assets that says
/// nothing of itself is known.
const ASSETS: [&str; 40] = [
    "ai",
    "animations",
    "behaviors",
    "biomes",
    "celestial",
    "cinematics",
    "codex",
    "collections",
    "damage",
    "dialog",
    "dungeons",
    "effects",
    "humanoid",
    "interface",
    "items",
    "leveling",
    "liquids",
    "monsters",
    "music",
    "npcs",
    "objects",
    "parallax",
    "particles",
    "plants",
    "projectiles",
    "quests",
    "radiomessages",
    "recipes",
    "scripts",
    "sfx",
    "species",
    "stagehands",
    "stats",
    "tech",
    "tenants",
    "tilesets",
    "treasure",
    "vehicles",
    "weather",
    "worldgen",
];

/// A pack or a folder the game loads.
struct Source<'p> {
    /// A pack's path; a folder's with a `/` at the end, empty at the archive's
    /// top.
    root: &'p str,
    /// The member that says what it is; none for a folder without one.
    file: Option<&'p str>,
    is_pack: bool,
    says: Metadata,
}

impl Source<'_> {
    /// What tells it from the others: the name mods know it by, else its path.
    fn key(&self) -> &str {
        match (&self.says.name, self.root.trim_end_matches('/')) {
            (Some(name), _) => name,
            (None, "") => "mod",
            (None, path) => path,
        }
    }

    fn title(&self) -> &str {
        match (&self.says.title, &self.says.name) {
            (Some(title), _) if !title.is_empty() => title,
            (_, Some(name)) => name,
            _ => "",
        }
    }
}

/// Compiles the artifact whose files are `paths`, each with its size. `None`:
/// nothing the game loads, or an installer, which umodm reads itself; and while a
/// pack is not read yet, which `range` then asks for.
pub fn compile(
    paths: &[(&str, u64)],
    bytes: &Bytes<'_>,
    range: &Range<'_>,
) -> Result<Option<Value>, String> {
    let files: Vec<&str> = paths.iter().map(|(path, _)| *path).collect();
    let installer = |path: &&str| path.to_lowercase().ends_with("fomod/moduleconfig.xml");
    if files.iter().any(installer) {
        return Ok(None);
    }
    let mut notes = Vec::new();
    let Some(sources) = sources(paths, &files, bytes, range, &mut notes)? else {
        return Ok(None);
    };
    let Some(first) = sources.first() else {
        return match notes.first() {
            Some(why) => Err(why.clone()),
            None => Ok(None),
        };
    };

    let mut own: Vec<&str> = Vec::new();
    for source in &sources {
        if !own.contains(&source.key()) {
            own.push(source.key());
        }
    }
    let alone = own.len() == 1;
    let name = if alone { first.title() } else { "" };
    let mut out = Map::new();
    out.insert("id".into(), json!(slug(name)));
    out.insert("name".into(), json!(name));

    let mut installed = Vec::new();
    let mut choices = Vec::new();
    let mut options = Vec::new();
    let mut provides = Vec::new();
    for key in &own {
        let variants: Vec<&Source<'_>> = sources.iter().filter(|it| it.key() == *key).collect();
        if let Some(name) = &variants[0].says.name {
            // Variants of two versions answer to the name alone.
            let mut versions = variants.iter().map(|it| it.says.version.as_deref());
            let version = versions.next().flatten().filter(|it| is_version(it));
            let same = versions.all(|other| other == version);
            provides.push(match version.filter(|_| same) {
                Some(version) => format!("{}@{version}", known_as(name)),
                None => known_as(name),
            });
        }
        if alone && variants.len() == 1 {
            installed = placed(&files, variants[0]);
            continue;
        }
        let single = variants.len() == 1;
        let mut values = Vec::new();
        for source in &variants {
            let path = source.root.trim_end_matches('/');
            let value = if single { "yes" } else { path };
            let label = if single { "Yes" } else { path };
            values.push(json!({ "id": value, "name": label }));
            options.push(json!({
                "id": if path.is_empty() { *key } else { path },
                "files": placed(&files, source),
                "when": [{ *key: [value] }],
            }));
        }
        if !alone {
            values.push(json!({ "id": "no", "name": "No" }));
        }
        let title = variants[0].title();
        choices.push(json!({
            "id": key,
            "name": if title.is_empty() { key } else { title },
            "default": values[0]["id"],
            "values": values,
        }));
    }
    out.insert("files".into(), Value::Array(installed));

    let mut depends: Vec<String> = Vec::new();
    let mut after: Vec<String> = Vec::new();
    let mut titles: BTreeMap<String, String> = BTreeMap::new();
    let mut told = Map::new();
    for source in &sources {
        let others = |list: &[String]| -> Vec<String> {
            let others = list.iter().filter(|name| {
                *name != BASE
                    && (source.says.name.as_ref() == Some(name) || !own.contains(&name.as_str()))
            });
            others.cloned().collect()
        };
        for name in others(&source.says.requires) {
            let known = known_as(&name);
            let engine = ENGINES.iter().find(|(own, _)| *own == name);
            let title = engine.map_or(name.as_str(), |(_, title)| title);
            if title != known {
                titles.insert(known.clone(), title.to_owned());
            }
            push(&mut depends, known);
        }
        for name in others(&source.says.includes) {
            // It is there or not with the program: no mod to load after.
            if name != OPEN {
                push(&mut after, known_as(&name));
            }
        }
        let mut fields = Map::new();
        fields.insert(field::PRIORITY.into(), number(source.says.priority));
        if let Some(name) = &source.says.name {
            fields.insert(field::NAME.into(), json!(name));
        }
        if let Some(file) = source.file {
            told.insert(file.to_owned(), Value::Object(fields));
        }
    }
    let outside: Vec<&str> = files
        .iter()
        .copied()
        .filter(|path| !sources.iter().any(|source| path.starts_with(source.root)))
        .filter(|path| {
            !is_doc(path) && !is_left_out(path) && !path.to_lowercase().ends_with(".pak")
        })
        .collect();
    if let Some(path) = outside.first() {
        notes.push(match outside.len() - 1 {
            0 => format!("not installed: {path}"),
            1 => format!("not installed: {path} and 1 other file"),
            more => format!("not installed: {path} and {more} other files"),
        });
    }

    let open = |source: &Source<'_>| {
        source.says.has_scripts
            || source.says.includes.iter().any(|name| name == OPEN)
            || files
                .iter()
                .any(|path| path.starts_with(source.root) && path.ends_with(".patch.lua"))
    };
    let better = sources.iter().any(open) && !depends.iter().any(|name| name == OPEN);
    // Of two mods with one name, the game loads one.
    let named = sources
        .iter()
        .filter_map(|source| source.says.name.as_ref());
    let mut conflicts: Vec<String> = Vec::new();
    for name in named {
        push(&mut conflicts, known_as(name));
    }
    out.insert("provides".into(), json!(provides));
    out.insert("depends".into(), json!(depends));
    out.insert(
        "better_with".into(),
        if better { json!([OPEN]) } else { json!([]) },
    );
    out.insert("conflicts".into(), json!(conflicts));
    out.insert("load_after".into(), json!(after));
    if !titles.is_empty() {
        out.insert("titles".into(), json!(titles));
    }
    out.insert("notes".into(), json!(notes));
    out.insert("metadata".into(), Value::Object(told));
    out.insert("choice".into(), Value::Array(choices));
    out.insert("option".into(), Value::Array(options));
    out.retain(|key, value| {
        matches!(key.as_str(), "id" | "name" | "files")
            || value.as_array().is_none_or(|list| !list.is_empty())
    });
    Ok(Some(Value::Object(out)))
}

/// What the game loads among `files`, the shallowest first; none while a pack is
/// not read yet. `notes` says what umodm leaves out.
fn sources<'p>(
    paths: &[(&'p str, u64)],
    files: &[&'p str],
    bytes: &Bytes<'_>,
    range: &Range<'_>,
    notes: &mut Vec<String>,
) -> Result<Option<Vec<Source<'p>>>, String> {
    let mut found: Vec<Source<'p>> = Vec::new();
    let mut folders: Vec<(&str, &str)> = files
        .iter()
        .filter(|path| !is_left_out(path))
        .filter_map(|path| Some((says_of(path)?, *path)))
        .collect();
    folders.sort_by_key(|(root, file)| (depth(root), *root, !file.ends_with(SAYS[0])));
    for (root, file) in folders {
        // A folder inside a mod's is that mod's own affair.
        if found.iter().any(|source| root.starts_with(source.root)) {
            continue;
        }
        let read = bytes(file).ok_or_else(|| format!("{file} was not read"))?;
        let said = metadata::parse(read).map_err(|why| format!("{file}: {why}"))?;
        found.push(Source {
            root,
            file: Some(file),
            is_pack: false,
            says: Metadata::of(&said),
        });
    }

    let mut waits = false;
    for &(path, size) in paths {
        let (folder, name) = path
            .rsplit_once('/')
            .map_or(("", path), |(folder, name)| (folder, name));
        let deeper = |source: &Source<'_>| {
            !source.is_pack
                && path.starts_with(source.root)
                && folder != source.root.trim_end_matches('/')
        };
        if !name.to_lowercase().ends_with(".pak") || is_left_out(path) || found.iter().any(deeper) {
            continue;
        }
        let says = match pak::read(path, size, range)? {
            None => {
                waits = true;
                continue;
            }
            Some(Pack::Other) => {
                notes.push(format!("not installed: {path} (not a Starbound mod)"));
                continue;
            }
            Some(Pack::Says(said)) => Metadata::of(&said),
        };
        let engine = ENGINES
            .iter()
            .find(|(own, _)| says.name.as_deref() == Some(own));
        if says.name.as_deref() == Some(BASE) {
            notes.push(format!("not installed: {path} (part of Starbound itself)"));
        } else if let Some((_, title)) = engine {
            notes.push(format!("not installed: {path} (part of {title})"));
        } else {
            found.push(Source {
                root: path,
                file: Some(path),
                is_pack: true,
                says,
            });
        }
    }
    if waits {
        return Ok(None);
    }

    if found.is_empty()
        && notes.is_empty()
        && let Some(root) = bare(files)
    {
        let old = files.iter().find(|path| {
            path.strip_prefix(root)
                .is_some_and(|rest| !rest.contains('/') && rest.ends_with(OLD))
        });
        if let Some(file) = old {
            notes.push(format!(
                "{file} is for a version of Starbound before 1.0. The mod may not work"
            ));
        }
        found.push(Source {
            root,
            file: None,
            is_pack: false,
            says: Metadata::default(),
        });
    }
    found.sort_by_key(|source| (depth(source.root.trim_end_matches('/')), !source.is_pack));
    Ok(Some(found))
}

/// The folder whose own file `path` is, when that says what the folder is.
fn says_of(path: &str) -> Option<&str> {
    let (root, name) = path
        .rfind('/')
        .map_or(("", path), |at| path.split_at(at + 1));
    SAYS.contains(&name).then_some(root)
}

/// The shallowest folder of `files` laid out as the game's own, for a mod that
/// says nothing of itself: one that has a `.modinfo`, or patches or adds files in
/// a folder the game has.
fn bare<'p>(files: &[&'p str]) -> Option<&'p str> {
    let roots = files
        .iter()
        .filter(|path| !is_left_out(path))
        .filter_map(|path| {
            if path.ends_with(OLD) {
                return Some(path.rfind('/').map_or("", |at| &path[..=at]));
            }
            let mut from = 0;
            for part in path.split('/') {
                let deeper = from + part.len() < path.len();
                if deeper && ASSETS.contains(&part.to_ascii_lowercase().as_str()) {
                    return Some(&path[..from]);
                }
                from += part.len() + 1;
            }
            let name = path.rsplit('/').next()?;
            name.ends_with(".patch")
                .then(|| &path[..path.len() - name.len()])
        });
    roots.min_by_key(|root| (root.matches('/').count(), *root))
}

/// The files of `source`, each with where it lands.
fn placed(files: &[&str], source: &Source<'_>) -> Vec<Value> {
    // umodm puts the mod's own name there.
    let name = source.says.name.as_deref().and_then(file_name);
    let name = name.unwrap_or_else(|| "{folder}".into());
    if source.is_pack {
        return vec![json!({ "file": source.root, "to": format!("{name}.pak") })];
    }
    files
        .iter()
        .filter(|path| !is_left_out(path))
        .filter_map(|path| {
            let rest = path.strip_prefix(source.root)?;
            // A pack beside it is another way to have the same mod.
            let pack = !rest.contains('/') && rest.to_lowercase().ends_with(".pak");
            (!pack).then(|| json!({ "file": path, "to": format!("{name}/{rest}") }))
        })
        .collect()
}

/// `name` as a file every system takes, and one the game does not skip, as it
/// does those that start with `.` or `_`.
fn file_name(name: &str) -> Option<String> {
    let clean: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '{' | '}' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let clean = clean.trim_start_matches(['.', '_', ' ']);
    let clean: String = clean.chars().take(100).collect();
    let clean = clean.trim_end_matches(['.', ' ']);
    (!clean.is_empty()).then(|| clean.to_owned())
}

/// `name` as umodm knows it: one without spaces, `@` or a `[` in front (SPEC §12
/// `provides`), those written as an address has them.
fn known_as(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for (at, c) in name.char_indices() {
        if c.is_whitespace() || matches!(c, '@' | '%') || c == '[' && at == 0 {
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

/// Whether umodm reads `text` as a version (SPEC §12): dotted numbers, then maybe
/// a pre-release.
fn is_version(text: &str) -> bool {
    let (numbers, _) = text.split_once(['-', '+']).unwrap_or((text, ""));
    !text.contains(|c: char| c.is_whitespace() || c == '@')
        && numbers.split('.').all(|part| part.parse::<u64>().is_ok())
}

/// A priority as a field of the metadata: whole, or as text.
fn number(priority: f64) -> Value {
    if priority.fract() == 0.0 && priority.abs() < 9e15 {
        json!(priority as i64)
    } else {
        json!(priority.to_string())
    }
}

fn push(list: &mut Vec<String>, name: String) {
    if !list.contains(&name) {
        list.push(name);
    }
}

fn depth(root: &str) -> usize {
    root.matches('/').count()
}

fn is_left_out(path: &str) -> bool {
    path.split('/').any(|part| LEFT_OUT.contains(&part))
}

/// Whether a file beside the mods is for people to read.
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
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pak::packed;

    /// The mod of `files`.
    fn read(files: &[(&str, Vec<u8>)]) -> Result<Option<Value>, String> {
        let paths: Vec<(&str, u64)> = files
            .iter()
            .map(|(path, it)| (*path, it.len() as u64))
            .collect();
        let bytes = |path: &str| {
            let file = files.iter().find(|(own, _)| *own == path);
            file.map(|(_, bytes)| bytes.as_slice())
        };
        let range = |path: &str, offset: u64, length: u64| {
            bytes(path)?.get(offset as usize..(offset + length) as usize)
        };
        compile(&paths, &bytes, &range)
    }

    fn pack(metadata: Value) -> Vec<u8> {
        packed(&metadata, &[("/player.config.patch", b"[]")])
    }

    #[test]
    fn a_pack_lands_under_the_name_mods_know_it_by() {
        let lamps = json!({
            "name": "Lamps & More: @home", "friendlyName": "^green;Lamps^reset;", "version": "1.2",
            "priority": 0.5, "requires": ["base", "Light Kit", "opensb_base"],
            "includes": ["[old] lamps", "Light Kit"],
        });
        let read = read(&[
            ("Lamps/contents.pak", pack(lamps)),
            ("Lamps/readme.txt", vec![]),
        ]);
        assert_eq!(
            read.unwrap().unwrap(),
            json!({
                "id": "lamps", "name": "Lamps",
                "files": [{ "file": "Lamps/contents.pak", "to": "Lamps & More_ @home.pak" }],
                "provides": ["Lamps%20&%20More:%20%40home@1.2"],
                "depends": ["Light%20Kit", "opensb_base"],
                "conflicts": ["Lamps%20&%20More:%20%40home"],
                "load_after": ["%5Bold]%20lamps", "Light%20Kit"],
                "titles": { "Light%20Kit": "Light Kit", "opensb_base": "OpenStarbound" },
                "metadata": { "Lamps/contents.pak": { "Priority": "0.5", "Name": "Lamps & More: @home" } },
            })
        );
    }

    #[test]
    fn a_mod_with_parts_for_openstarbound_says_so() {
        let better = |metadata: Value| {
            let read = read(&[("a.pak", pack(metadata))]).unwrap().unwrap();
            (
                read.get("better_with").cloned(),
                read.get("load_after").cloned(),
            )
        };
        let yes = (Some(json!(["opensb_base"])), None);
        assert_eq!(
            better(json!({ "name": "a", "includes": ["opensb_base"] })),
            yes
        );
        let scripts = json!({ "name": "a", "scripts": { "onLoad": ["/a.lua"] } });
        assert_eq!(better(scripts), yes);
        // One it cannot do without is a need.
        assert_eq!(
            better(json!({ "name": "a", "requires": ["opensb_base"], "scripts": {} })).0,
            None
        );
        let folder = read(&[
            ("a/_metadata", b"{\"name\":\"a\"}".to_vec()),
            ("a/items/b.item.patch.lua", vec![]),
        ]);
        assert_eq!(
            folder.unwrap().unwrap()["better_with"],
            json!(["opensb_base"])
        );
    }

    #[test]
    fn a_folder_lands_whole_but_for_what_is_its_authors() {
        let files = [
            (
                "Lamps-main/.metadata",
                b"{ \"name\": \"_lamps\", \"version\": \"Beta 2\" }".to_vec(),
            ),
            ("Lamps-main/objects/lamp.object", vec![]),
            ("Lamps-main/objects/more/_metadata", b"not read".to_vec()),
            ("Lamps-main/.git/config", vec![]),
            ("other.exe", vec![]),
        ];
        let read = read(&files).unwrap().unwrap();
        assert_eq!(read["name"], "_lamps");
        assert_eq!(read["provides"], json!(["_lamps"]));
        let files = read["files"].as_array().unwrap();
        let to: Vec<&str> = files
            .iter()
            .map(|file| file["to"].as_str().unwrap())
            .collect();
        assert_eq!(
            to,
            [
                "lamps/.metadata",
                "lamps/objects/lamp.object",
                "lamps/objects/more/_metadata"
            ]
        );
        assert_eq!(
            read["metadata"],
            json!({ "Lamps-main/.metadata": { "Priority": 0, "Name": "_lamps" } })
        );
        assert_eq!(read["notes"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn several_packs_are_the_users_to_choose() {
        let one = |name: &str| pack(json!({ "name": name, "requires": ["core"] }));
        // Two of one name are one or the other; of two names, each may go.
        let both = [
            ("Big/lamps.pak", one("lamps")),
            ("Small/lamps.pak", one("lamps")),
        ];
        let variants = read(&both).unwrap().unwrap();
        assert_eq!(variants["name"], "lamps");
        let values = &variants["choice"][0]["values"];
        assert_eq!(values[0]["id"], "Big/lamps.pak");
        assert_eq!(
            (
                values.as_array().unwrap().len(),
                &variants["choice"][0]["default"]
            ),
            (2, &values[0]["id"])
        );
        let parts = read(&[("lamps.pak", one("lamps")), ("core.pak", one("core"))])
            .unwrap()
            .unwrap();
        assert_eq!(parts["choice"].as_array().unwrap().len(), 2);
        assert_eq!(parts["choice"][1]["values"][1]["id"], "no");
        assert_eq!(parts["provides"], json!(["lamps", "core"]));
        // Each has the other: only what asks for itself stays asked, which the
        // game cannot do.
        assert_eq!(parts["depends"], json!(["core"]));
        // A folder beside the pack made from it is another way to have it.
        let with_folder = [
            ("_metadata", b"{\"name\":\"lamps\"}".to_vec()),
            ("a.object", vec![]),
            ("lamps.pak", one("lamps")),
        ];
        let read = read(&with_folder).unwrap().unwrap();
        assert_eq!(read["choice"][0]["default"], "lamps.pak");
        assert_eq!(read["option"][1]["files"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_mod_that_says_nothing_is_known_by_its_folders() {
        let bare = read(&[
            ("x/items/a.item", vec![]),
            ("x/player.config.patch", vec![]),
            ("x/readme.md", vec![]),
        ]);
        let bare = bare.unwrap().unwrap();
        assert_eq!(bare["files"][0]["to"], "{folder}/items/a.item");
        assert_eq!(bare["files"].as_array().unwrap().len(), 3);
        let old = read(&[("x/mod.modinfo", vec![]), ("x/assets/items/a.item", vec![])])
            .unwrap()
            .unwrap();
        assert!(old["notes"][0].as_str().unwrap().contains("before 1.0"));
        assert_eq!(old["files"][1]["to"], "{folder}/assets/items/a.item");
        // Nothing of the game's.
        assert_eq!(read(&[("a.dll", vec![]), ("readme.txt", vec![])]), Ok(None));
        assert_eq!(
            read(&[("fomod/ModuleConfig.xml", vec![]), ("a.pak", vec![])]),
            Ok(None)
        );
    }

    #[test]
    fn the_games_own_packs_are_no_mods() {
        let base = [("packed.pak", pack(json!({ "name": "base" })))];
        assert!(
            read(&base)
                .unwrap_err()
                .contains("part of Starbound itself")
        );
        let engine = [(
            "opensb.pak",
            pack(json!({ "name": "opensb_base", "requires": ["base"] })),
        )];
        assert!(read(&engine).unwrap_err().contains("OpenStarbound"));
        assert!(
            read(&[("a.pak", b"PK\x03\x04 something else".to_vec())])
                .unwrap_err()
                .contains("not a Starbound mod")
        );
        assert!(
            read(&[("_metadata", b"{".to_vec())])
                .unwrap_err()
                .contains("_metadata")
        );
    }

    #[test]
    fn a_number_reads_as_a_version_and_words_do_not() {
        assert!(is_version("1.4.4") && is_version("6.5.2-beta.1") && is_version("2"));
        assert!(!is_version("2.00 Alpha Gold") && !is_version("v1.2") && !is_version("1.4.x"));
    }
}
