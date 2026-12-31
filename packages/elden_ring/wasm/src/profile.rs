//! The profiles mods ship: which of their folders and DLLs a mod loader
//! takes, in which order, and with which options.
//!
//! - Mod Engine 3's `.me3`, TOML
//!   (https://me3.help/en/latest/configuration-reference/). Of two packages
//!   with one file, the later wins
//!   (https://github.com/garyttierney/me3/blob/v0.14.0/crates/mod-host-assets/src/mapping.rs).
//!   DLLs load in the order the file lists them, moved by their `load_after`
//!   and `load_before`, those with `load_early` first
//!   (https://github.com/garyttierney/me3/blob/v0.14.0/crates/cli/src/db/profile.rs).
//! - Mod Engine 2's `config_eldenring.toml`, which its launcher may be given
//!   under another name. Of two folders with one file, the first wins
//!   (https://github.com/soulsmods/ModEngine2/blob/main/src/modengine/ext/mod_loader/archive_file_overrides.cpp).
//!
//! Both name paths from their own folder, whatever the case, with either slash.

use toml::{Table, Value};

/// The names Mod Engine 3 has for the game.
const GAME: [&str; 3] = ["eldenring", "elden-ring", "er"];

/// What a Mod Engine 2 settings file for another game has in its name.
const OTHER_GAMES: [&str; 4] = ["darksouls", "sekiro", "armoredcore", "nightreign"];

/// A DLL a profile loads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Native {
    /// The file, as the artifact spells it.
    pub path: String,
    /// What the profile says of how it loads, as it goes after the path in a
    /// `.me3`: `, load_early = true`.
    pub how: String,
}

/// What a profile in an artifact says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    /// The profile's own path.
    pub path: String,
    /// The folders it serves to the game, as the artifact spells them: of two
    /// that hold one file, the later wins.
    pub packages: Vec<String>,
    /// The DLLs it loads, in order.
    pub natives: Vec<Native>,
    /// The options it sets for the whole game: a line of a `.me3` each, one of a
    /// section with the section before it.
    pub settings: Vec<String>,
    /// The files and folders it names that the artifact lacks.
    pub missing: Vec<String>,
    /// What umodm does not take from it, for people.
    pub notes: Vec<String>,
}

/// Whether `path` is a profile, by its name.
pub fn is_profile(path: &str) -> bool {
    let name = file_name(path).to_ascii_lowercase();
    name.ends_with(".me3") || is_config(&name)
}

/// Whether `name`, in lowercase, is a settings file of Mod Engine 2 for this
/// game.
fn is_config(name: &str) -> bool {
    name.starts_with("config_")
        && name.ends_with(".toml")
        && !OTHER_GAMES.iter().any(|other| name.contains(other))
}

/// The last part of a `/`-separated path.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The folder `path` lies in, empty for the artifact's top.
pub fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// Reads the profile at `path`, whose content is `bytes`, among the artifact's
/// `files`. None when it is for another game, or no profile after all; `Err`
/// says why it cannot be read.
pub fn read(path: &str, bytes: &[u8], files: &[String]) -> Result<Option<Profile>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not text in UTF-8".to_owned())?;
    let text = text.trim_start_matches('\u{feff}');
    let table: Table = text
        .parse()
        .map_err(|error: toml::de::Error| error.message().to_owned())?;
    let tree = Tree {
        base: folder(path),
        files,
    };
    let mut profile = if is_config(&file_name(path).to_ascii_lowercase()) {
        config(&table, &tree)
    } else {
        me3(&table, &tree)?
    };
    if let Some(profile) = &mut profile {
        path.clone_into(&mut profile.path);
    }
    Ok(profile)
}

/// The artifact, as a profile in its folder `base` sees it.
struct Tree<'f> {
    base: &'f str,
    files: &'f [String],
}

impl Tree<'_> {
    /// The path `named` stands for in the artifact; none outside it.
    fn resolve(&self, named: &str) -> Option<String> {
        let named = named.trim().replace('\\', "/");
        if named.starts_with('/') || named.contains(':') {
            return None;
        }
        let mut parts: Vec<&str> = self.base.split('/').filter(|p| !p.is_empty()).collect();
        for part in named.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop()?;
                }
                part => parts.push(part),
            }
        }
        Some(parts.join("/"))
    }

    /// The file `named` stands for, as the artifact spells it.
    fn file(&self, named: &str) -> Option<String> {
        let path = self.resolve(named)?;
        let mut files = self.files.iter();
        files.find(|file| file.eq_ignore_ascii_case(&path)).cloned()
    }

    /// The folder `named` stands for, as the artifact spells it.
    fn folder(&self, named: &str) -> Option<String> {
        let path = self.resolve(named)?;
        if path.is_empty() {
            return Some(path);
        }
        self.files.iter().find_map(|file| {
            let own = file.get(..path.len())?;
            let inside = file.as_bytes().get(path.len()) == Some(&b'/');
            (inside && own.eq_ignore_ascii_case(&path)).then(|| own.to_owned())
        })
    }
}

/// An entry of a `.me3`, with what orders it.
struct Entry<T> {
    /// The name the others order themselves by.
    id: String,
    after: Vec<String>,
    before: Vec<String>,
    what: T,
}

/// Reads the `[modengine]` and `[extension.mod_loader]` of Mod Engine 2.
fn config(table: &Table, tree: &Tree<'_>) -> Option<Profile> {
    let engine = table.get("modengine").and_then(Value::as_table);
    let loader = table
        .get("extension")
        .and_then(|extension| extension.get("mod_loader"));
    if engine.is_none() && loader.is_none() {
        return None;
    }
    let mut profile = Profile::default();
    let dlls = engine.and_then(|engine| engine.get("external_dlls"));
    for named in dlls.and_then(Value::as_array).into_iter().flatten() {
        let Some(named) = named.as_str() else {
            continue;
        };
        match tree.file(named) {
            Some(path) => profile.natives.push(Native {
                path,
                how: String::new(),
            }),
            None => profile.missing.push(named.to_owned()),
        }
    }
    let mods = loader.and_then(|loader| loader.get("mods"));
    for own in mods.and_then(Value::as_array).into_iter().flatten() {
        let on = own.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let Some(named) = own.get("path").and_then(Value::as_str).filter(|_| on) else {
            continue;
        };
        match tree.folder(named) {
            Some(path) => profile.packages.push(path),
            None => profile.missing.push(named.to_owned()),
        }
    }
    // The first wins there.
    profile.packages.reverse();
    Some(profile)
}

/// Reads a `.me3`.
fn me3(table: &Table, tree: &Tree<'_>) -> Result<Option<Profile>, String> {
    match table.get("profileVersion").and_then(Value::as_str) {
        Some("v1") => {}
        Some(other) => return Err(format!("it is a profile of version {other}")),
        None => return Err("it gives no profileVersion".into()),
    }
    let games: Vec<&str> = entries(table, &["supports"])
        .filter_map(|own| own.get("game")?.as_str())
        .collect();
    let is_ours = |game: &&str| GAME.iter().any(|name| name.eq_ignore_ascii_case(game));
    if !games.is_empty() && !games.iter().any(is_ours) {
        return Ok(None);
    }
    let mut profile = Profile::default();

    let mut packages = Vec::new();
    for own in entries(table, &["packages", "package"]).filter(|own| is_on(own)) {
        let Some(named) = path_of(own) else {
            continue;
        };
        let Some(path) = tree.folder(named) else {
            profile.missing.push(named.to_owned());
            continue;
        };
        let id = own.get("id").and_then(Value::as_str).unwrap_or(named);
        packages.push(entry(id, own, path));
    }
    profile.packages = ordered(packages, &mut profile.notes);

    let mut natives = Vec::new();
    for own in entries(table, &["natives", "native"]).filter(|own| is_on(own)) {
        let Some(named) = path_of(own) else {
            continue;
        };
        let Some(path) = tree.file(named) else {
            profile.missing.push(named.to_owned());
            continue;
        };
        let id = file_name(&path).to_owned();
        let how = how(own, &id, &mut profile.notes);
        natives.push(entry(&id, own, Native { path, how }));
    }
    profile.natives = ordered(natives, &mut profile.notes);
    // Those that load before the game's own code come first, in any order.
    profile
        .natives
        .sort_by_key(|native| !native.how.contains(EARLY));

    options(table, &mut profile);
    Ok(Some(profile))
}

/// What the entry of a DLL that loads before the game's own code says.
pub const EARLY: &str = ", load_early = true";

/// The tables of the lists `names`, one list under several names.
fn entries<'t>(table: &'t Table, names: &'static [&str]) -> impl Iterator<Item = &'t Table> {
    names
        .iter()
        .filter_map(|name| table.get(*name)?.as_array())
        .flatten()
        .filter_map(Value::as_table)
}

fn is_on(own: &Table) -> bool {
    own.get("enabled").and_then(Value::as_bool).unwrap_or(true)
}

fn path_of(own: &Table) -> Option<&str> {
    own.get("path").or_else(|| own.get("source"))?.as_str()
}

fn entry<T>(id: &str, own: &Table, what: T) -> Entry<T> {
    let ids = |name: &str| -> Vec<String> {
        let list = own.get(name).and_then(Value::as_array);
        list.into_iter()
            .flatten()
            .filter_map(|other| Some(other.get("id")?.as_str()?.to_owned()))
            .collect()
    };
    Entry {
        id: id.to_owned(),
        after: ids("load_after"),
        before: ids("load_before"),
        what,
    }
}

/// `list` in its order, but where an entry asks to come after or before another.
/// `notes` gets those it asks for in vain.
fn ordered<T>(list: Vec<Entry<T>>, notes: &mut Vec<String>) -> Vec<T> {
    let at = |id: &str| list.iter().position(|entry| entry.id == id);
    let mut first: Vec<Vec<usize>> = vec![Vec::new(); list.len()];
    for (index, entry) in list.iter().enumerate() {
        for (others, after) in [(&entry.after, true), (&entry.before, false)] {
            for other in others {
                match at(other) {
                    Some(other) if after => first[index].push(other),
                    Some(other) => first[other].push(index),
                    None => notes.push(format!(
                        "{} asks to load {} {other}, which is another mod's: say it in the order \
                         of your mods",
                        entry.id,
                        if after { "after" } else { "before" },
                    )),
                }
            }
        }
    }
    let mut left: Vec<Option<T>> = list.into_iter().map(|entry| Some(entry.what)).collect();
    let mut sorted = Vec::with_capacity(left.len());
    while sorted.len() < left.len() {
        let ready = |index: &usize| {
            left[*index].is_some() && first[*index].iter().all(|other| left[*other].is_none())
        };
        // Those that wait for each other keep their order.
        let next = (0..left.len())
            .find(ready)
            .or_else(|| left.iter().position(Option::is_some));
        sorted.extend(next.and_then(|next| left[next].take()));
    }
    sorted
}

/// What the entry `own` of the DLL `name` says of how it loads.
fn how(own: &Table, name: &str, notes: &mut Vec<String>) -> String {
    let mut how = String::new();
    if own.get("load_early").and_then(Value::as_bool) == Some(true) {
        how.push_str(EARLY);
    }
    if let Some(first) = own.get("initializer") {
        let function = first.get("function").and_then(Value::as_str);
        let delay = first.get("delay").and_then(|delay| delay.get("ms"));
        match (function, delay.and_then(Value::as_integer)) {
            (Some(function), _) => {
                let function = quoted(function);
                how.push_str(&format!(", initializer = {{ function = {function} }}"));
            }
            (None, Some(ms)) => {
                how.push_str(&format!(", initializer = {{ delay = {{ ms = {ms} }} }}"));
            }
            (None, None) => notes.push(format!("the initializer of {name} is not one umodm knows")),
        }
    }
    if let Some(last) = own.get("finalizer").and_then(Value::as_str) {
        how.push_str(&format!(", finalizer = {}", quoted(last)));
    }
    how
}

/// Adds to `profile` the options of `table` that are not Mod Engine 3's own
/// defaults.
fn options(table: &Table, profile: &mut Profile) {
    let on = |name: &str| table.get(name).and_then(Value::as_bool);
    if let Some(name) = table.get("savefile").and_then(Value::as_str) {
        // Mod Engine 3 does not start the game with another.
        let is_name = |c: char| !c.is_control() && !r#"<>:"/\|?*"#.contains(c);
        if !name.is_empty() && name.chars().all(is_name) {
            profile
                .settings
                .push(format!("savefile = {}", quoted(name)));
            profile.notes.push(format!(
                "it plays on a save of its own, {name}: Mod Engine 3 copies yours into it the \
                 first time, and yours stays as it is"
            ));
        }
    }
    let endings = table.get("savefile_exts").and_then(Value::as_array);
    let endings: Vec<String> = endings
        .into_iter()
        .flatten()
        .filter_map(|ending| Some(quoted(ending.as_str()?)))
        .collect();
    if !endings.is_empty() {
        let endings = endings.join(", ");
        profile
            .settings
            .push(format!("savefile_exts = [{endings}]"));
    }
    if on("disable_arxan") == Some(true) {
        profile.settings.push("disable_arxan = true".into());
    }
    if on("mem_patch").or_else(|| on("patch_mem")) == Some(false) {
        profile.settings.push("mem_patch = false".into());
    }
    if let Some(size) = table.get("mem_patch_heap_size").and_then(Value::as_integer) {
        profile
            .settings
            .push(format!("mem_patch_heap_size = {size}"));
    }
    if let Some(properties) = table.get("debug_properties").and_then(Value::as_table) {
        properties_of(properties, "", &mut profile.settings);
    }
    if on("start_online") == Some(true) {
        profile.notes.push(
            "it asks to start the game online, for a server of its own: umodm starts Elden Ring \
             offline, where mods cannot get you banned"
                .into(),
        );
    }
}

/// The properties of `table`, each under its whole name, as Mod Engine 3 reads
/// one in a table of its own.
fn properties_of(table: &Table, above: &str, settings: &mut Vec<String>) {
    for (key, value) in table {
        let name = format!("{above}{key}");
        let value = match value {
            Value::Table(inner) => {
                properties_of(inner, &format!("{name}."), settings);
                continue;
            }
            Value::String(text) => quoted(text),
            Value::Integer(number) => number.to_string(),
            Value::Float(number) => format!("{number:?}"),
            Value::Boolean(on) => on.to_string(),
            Value::Datetime(_) | Value::Array(_) => continue,
        };
        // A key with `=` would end there for umodm.
        if !name.contains('=') {
            settings.push(format!("[debug_properties] {} = {value}", quoted(&name)));
        }
    }
}

/// `text` as a TOML string on one line.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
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

    fn files(list: &[&str]) -> Vec<String> {
        list.iter().map(|path| (*path).to_owned()).collect()
    }

    fn profile(path: &str, text: &str, list: &[&str]) -> Profile {
        read(path, text.as_bytes(), &files(list)).unwrap().unwrap()
    }

    /// The shape The Convergence ships its profile in, beside its mod folder.
    #[test]
    fn a_profile_names_folders_and_dlls_from_its_own_folder() {
        let read = profile(
            "Big Mod/me3/big mod.me3",
            r#"
profileVersion = "v1"
savefile = "ER0000.big"

[[supports]]
game = "eldenring"

[[package]]
id = "big"
path = "./../mod"

[[natives]]
path = './../Mod/dll/B.dll'

[[natives]]
path = '..\mod\dll\a.dll'

[[natives]]
path = '../SeamlessCoop/ersc.dll'
"#,
            &[
                "Big Mod/me3/big mod.me3",
                "Big Mod/mod/dll/A.dll",
                "Big Mod/mod/dll/B.dll",
                "Big Mod/mod/regulation.bin",
            ],
        );
        assert_eq!(read.packages, ["Big Mod/mod"]);
        let natives: Vec<&str> = read.natives.iter().map(|it| it.path.as_str()).collect();
        assert_eq!(natives, ["Big Mod/mod/dll/B.dll", "Big Mod/mod/dll/A.dll"]);
        assert_eq!(read.missing, ["../SeamlessCoop/ersc.dll"]);
        assert_eq!(read.settings, [r#"savefile = "ER0000.big""#]);
        assert!(read.notes[0].contains("a save of its own, ER0000.big"));
    }

    #[test]
    fn a_dll_keeps_how_its_profile_loads_it() {
        let read = profile(
            "x.me3",
            r#"
profileVersion = "v1"
start_online = true
disable_arxan = true
mem_patch = false
natives = [
  { path = "late.dll", initializer = { delay = { ms = 500 } } },
  { path = "off.dll", enabled = false },
  { path = "early.dll", load_early = true, initializer = { function = "go" }, finalizer = "stop" },
  { path = "plain.asi" },
]

[debug_properties]
Game.Debug.IsOn = true
"Menu.Name" = "a \"b\""
"#,
            &["late.dll", "early.dll", "off.dll", "plain.asi", "x.me3"],
        );
        let natives: Vec<(&str, &str)> = read
            .natives
            .iter()
            .map(|it| (it.path.as_str(), it.how.as_str()))
            .collect();
        assert_eq!(
            natives,
            [
                (
                    "early.dll",
                    ", load_early = true, initializer = { function = \"go\" }, finalizer = \"stop\""
                ),
                ("late.dll", ", initializer = { delay = { ms = 500 } }"),
                ("plain.asi", ""),
            ]
        );
        assert_eq!(
            read.settings,
            [
                "disable_arxan = true",
                "mem_patch = false",
                "[debug_properties] \"Game.Debug.IsOn\" = true",
                "[debug_properties] \"Menu.Name\" = \"a \\\"b\\\"\"",
            ]
        );
        assert!(read.notes[0].contains("offline"), "{:?}", read.notes);
    }

    #[test]
    fn entries_move_where_they_ask_to() {
        let read = profile(
            "x.me3",
            r#"
profileVersion = "v1"
packages = [
  { id = "ui", path = "ui", load_after = [{ id = "base", optional = false }] },
  { id = "last", path = "last" },
  { id = "base", path = "base" },
]
natives = [
  { path = "a.dll", load_after = [{ id = "ersc.dll", optional = true }] },
  { path = "b.dll", load_before = [{ id = "a.dll", optional = false }] },
]
"#,
            &["ui/x", "last/x", "base/x", "a.dll", "b.dll"],
        );
        assert_eq!(read.packages, ["last", "base", "ui"]);
        let natives: Vec<&str> = read.natives.iter().map(|it| it.path.as_str()).collect();
        assert_eq!(natives, ["b.dll", "a.dll"]);
        assert_eq!(
            read.notes,
            [
                "a.dll asks to load after ersc.dll, which is another mod's: say it in the order of your mods"
            ]
        );
    }

    /// Two that wait for each other keep the order they are listed in.
    #[test]
    fn a_circle_ends() {
        let read = profile(
            "x.me3",
            r#"
profileVersion = "v1"
natives = [
  { path = "a.dll", load_after = [{ id = "b.dll", optional = false }] },
  { path = "b.dll", load_after = [{ id = "a.dll", optional = false }] },
]
"#,
            &["a.dll", "b.dll"],
        );
        let natives: Vec<&str> = read.natives.iter().map(|it| it.path.as_str()).collect();
        assert_eq!(natives, ["a.dll", "b.dll"]);
    }

    /// Mod Engine 2 takes a file from the first folder that has it.
    #[test]
    fn the_settings_of_mod_engine_2_are_a_profile() {
        let list = files(&[
            "config_big.toml",
            "mod/regulation.bin",
            "extra/a",
            "dll/x.dll",
        ]);
        let text = r#"
[modengine]
external_dlls = ["dll\\x.dll", "dll\\gone.dll"]

[extension.mod_loader]
enabled = true
mods = [
    { enabled = true, name = "extra", path = "extra" },
    { enabled = false, name = "old", path = "old" },
    { enabled = true, name = "default", path = "mod" },
]
"#;
        let read = read("config_big.toml", text.as_bytes(), &list)
            .unwrap()
            .unwrap();
        assert_eq!(read.packages, ["mod", "extra"]);
        assert_eq!(read.natives[0].path, "dll/x.dll");
        assert_eq!(read.missing, ["dll\\gone.dll"]);
        assert!(is_profile("a/config_eldenring.toml"));
        assert!(!is_profile("a/config_darksouls3.toml"));
    }

    #[test]
    fn what_is_no_profile_of_the_game_is_told_apart() {
        let other = "profileVersion = \"v1\"\n[[supports]]\ngame = \"nightreign\"\n";
        assert_eq!(read("x.me3", other.as_bytes(), &[]), Ok(None));
        assert_eq!(read("config_x.toml", b"[other]\na = 1\n", &[]), Ok(None));
        assert!(read("x.me3", b"profileVersion = \"v2\"", &[]).is_err());
        assert!(read("x.me3", b"not toml", &[]).is_err());
    }
}
