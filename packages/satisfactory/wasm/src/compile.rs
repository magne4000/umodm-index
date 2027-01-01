//! The `mod` format: a Satisfactory mod, compiled to the Mod JSON umodm reads
//! (SPEC §12 `[[mod]]`).
//!
//! A mod is an Unreal plugin: a folder with a `<Reference>.uplugin`. It lands in
//! `FactoryGame/Mods/`, in a folder of that name, whatever the archive calls it.
//! An archive with several is one mod that installs them all. The game has three
//! builds, which take different files: an archive with a folder for each has an
//! option for each, and one that lacks a build needs another.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::range::{Range, Version};
use crate::uplugin::Uplugin;

/// The bytes of the artifact's file at a path, when `reads` matched it.
pub type Bytes<'a> = dyn Fn(&str) -> Option<&'a [u8]> + 'a;

/// The folder of the plugins that load as features of the game.
const FEATURES: &str = "GameFeatures";

/// The fact that says which build of the game it is (SPEC §5 Facts).
const BUILD: &str = "build";

/// A build of the game, with files of its own.
struct Target {
    /// What Unreal Engine calls it, and so the folder of its files.
    folder: &'static str,
    /// The value of the fact.
    build: &'static str,
    /// What people call it.
    title: &'static str,
}

const TARGETS: [Target; 3] = [
    Target {
        folder: "Windows",
        build: "windows",
        title: "the game",
    },
    Target {
        folder: "WindowsServer",
        build: "windows-server",
        title: "a Windows server",
    },
    Target {
        folder: "LinuxServer",
        build: "linux-server",
        title: "a Linux server",
    },
];

/// Which of `TARGETS` something is for.
type Targets = [bool; TARGETS.len()];

/// A plugin's folder in the archive.
struct Plugin<'p> {
    /// Its path with a `/` at the end; empty at the archive's top.
    root: &'p str,
    /// Its `.uplugin`.
    file: &'p str,
    /// The name the game and other mods know it by.
    reference: &'p str,
    says: Uplugin,
    targets: Targets,
    /// Whether it is in a folder for one target.
    is_targeted: bool,
}

/// Compiles the artifact whose files are `paths`. `None`: no plugin, or an
/// installer, which umodm reads itself.
pub fn compile(paths: &[&str], bytes: &Bytes<'_>) -> Result<Option<Value>, String> {
    let installer = |path: &&str| path.to_lowercase().ends_with("fomod/moduleconfig.xml");
    if paths.iter().any(installer) {
        return Ok(None);
    }
    let plugins = plugins(paths, bytes)?;
    let Some(first) = plugins.first() else {
        return Ok(None);
    };
    let mut own: Vec<&str> = Vec::new();
    for plugin in &plugins {
        if !own.contains(&plugin.reference) {
            own.push(plugin.reference);
        }
    }
    // umodm names several plugins after their archive.
    let name = match own[..] {
        [reference] => first.says.title.as_deref().unwrap_or(reference),
        _ => "",
    };
    let id = Some(slug(name)).filter(|id| !id.is_empty());

    let copies = |reference| copies(&plugins, reference);
    // The archive is for a target when each of its plugins is.
    let covered: Targets = std::array::from_fn(|at| {
        own.iter()
            .all(|reference| copies(reference).any(|plugin| plugin.targets[at]))
    });
    if !covered.contains(&true) {
        return Err(
            "its plugins are for different builds of the game, so they cannot be installed \
                    together"
                .into(),
        );
    }
    let mut files = Vec::new();
    let mut chosen: [Vec<Value>; TARGETS.len()] = Default::default();
    for plugin in &plugins {
        if !plugin.is_targeted && copies(plugin.reference).count() == 1 {
            files.extend(placed(paths, plugin));
            continue;
        }
        for (at, chosen) in chosen.iter_mut().enumerate() {
            if !covered[at] || !plugin.targets[at] {
                continue;
            }
            if let Some(other) =
                copies(plugin.reference).find(|it| it.targets[at] && it.root != plugin.root)
            {
                return Err(format!(
                    "it has two copies of {}, {} and {}. Keep only one",
                    plugin.reference, plugin.file, other.file
                ));
            }
            chosen.extend(placed(paths, plugin));
        }
    }
    let options: Vec<Value> = TARGETS
        .iter()
        .zip(chosen)
        .filter(|(_, files)| !files.is_empty())
        .map(|(target, files)| {
            json!({
                "id": target.folder,
                "files": files,
                "when": [{ BUILD: [target.build] }],
            })
        })
        .collect();
    let needs = need(covered);

    let mut provides = Vec::new();
    for reference in &own {
        // Copies of two versions answer to the name alone.
        let mut versions = copies(reference).map(|it| it.says.version.as_deref());
        let version = versions.next().flatten();
        let same = versions.all(|other| other == version);
        let version = version.filter(|_| same).and_then(Version::read);
        let known = known_as(reference);
        provides.push(match version {
            Some(version) => format!("{known}@{}", version.text()),
            None => known,
        });
    }
    let mut depends: Vec<String> = Vec::new();
    let mut conflicts: Vec<String> = Vec::new();
    let mut titles: BTreeMap<String, &str> = BTreeMap::new();
    let mut notes: Vec<String> = Vec::new();
    let mut read = |text: &str, title: &str| {
        let range = Range::read(text);
        if range.is_none() {
            let note = format!("any version of {title} is accepted: umodm cannot read {text:?}");
            push(&mut notes, note);
        }
        range
    };
    for plugin in &plugins {
        for asked in &plugin.says.mods {
            let name = asked.name.as_str();
            if own.iter().any(|own| own.eq_ignore_ascii_case(name)) {
                continue;
            }
            let range = read(&asked.range, name);
            let known = known_as(name);
            if asked.is_optional {
                // It does without the mod, and not with another version of it.
                if let Some(outside) = range.and_then(|range| range.outside()) {
                    push(&mut conflicts, format!("{known}@{outside}"));
                }
                continue;
            }
            push(&mut depends, needed(&known, range.as_ref()));
            titles.insert(known, name);
        }
        if let Some(game) = &plugin.says.game {
            let range = read(game, "Satisfactory");
            push(&mut depends, needed("satisfactory", range.as_ref()));
        }
    }
    let outside: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|path| !plugins.iter().any(|plugin| path.starts_with(plugin.root)))
        .filter(|path| !is_doc(path) && !is_left_out(path))
        .collect();
    if let Some(path) = outside.first() {
        notes.push(match outside.len() - 1 {
            0 => format!("not installed: {path}"),
            1 => format!("not installed: {path} and 1 other file"),
            more => format!("not installed: {path} and {more} other files"),
        });
    }

    let mut out = Map::new();
    // A name with no letter an id takes leaves the reference.
    let id = id.unwrap_or_else(|| match own[..] {
        [reference] => slug(reference),
        _ => String::new(),
    });
    out.insert("id".into(), json!(id));
    out.insert("name".into(), json!(name));
    out.insert("files".into(), Value::Array(files));
    out.insert("provides".into(), json!(provides));
    out.insert("depends".into(), json!(depends));
    out.insert("conflicts".into(), json!(conflicts));
    if !titles.is_empty() {
        out.insert("titles".into(), json!(titles));
    }
    out.insert("notes".into(), json!(notes));
    if !options.is_empty() || needs.is_some() {
        out.insert("fact".into(), json!([{ "id": BUILD, "build": true }]));
    }
    out.insert("need".into(), Value::Array(needs.into_iter().collect()));
    out.insert("option".into(), Value::Array(options));
    out.retain(|key, value| {
        matches!(key.as_str(), "id" | "name" | "files")
            || value.as_array().is_none_or(|list| !list.is_empty())
    });
    Ok(Some(Value::Object(out)))
}

/// The plugins of that reference.
fn copies<'a, 'p>(
    plugins: &'a [Plugin<'p>],
    reference: &'a str,
) -> impl Iterator<Item = &'a Plugin<'p>> {
    plugins
        .iter()
        .filter(move |plugin| plugin.reference == reference)
}

/// The plugins among `paths`, the shallowest first.
fn plugins<'p>(paths: &[&'p str], bytes: &Bytes<'_>) -> Result<Vec<Plugin<'p>>, String> {
    // One deeper than `reads` goes is not read, and none of the mod's.
    let mut found: Vec<(&str, &str, &str, &[u8])> = paths
        .iter()
        .filter(|path| !is_left_out(path))
        .filter_map(|path| {
            let (root, reference) = plugin_folder(path)?;
            Some((root, reference, *path, bytes(path)?))
        })
        .collect();
    // Of two in one folder, the one the folder is named after.
    found.sort_by_key(|(root, reference, file, _)| {
        let folder = root.trim_end_matches('/').rsplit('/').next();
        (depth(root), *root, folder != Some(*reference), *file)
    });
    let mut plugins: Vec<Plugin<'_>> = Vec::new();
    for (root, reference, file, read) in found {
        // A plugin inside another's folder is that one's own affair.
        if plugins.iter().any(|plugin| root.starts_with(plugin.root)) {
            continue;
        }
        let says = Uplugin::read(read).map_err(|why| format!("{file}: {why}"))?;
        let folder = root
            .split('/')
            .find_map(|part| TARGETS.iter().position(|target| target.folder == part));
        plugins.push(Plugin {
            root,
            file,
            reference,
            says,
            targets: match folder {
                Some(own) => std::array::from_fn(|at| at == own),
                None => made_for(paths, root),
            },
            is_targeted: folder.is_some(),
        });
    }
    Ok(plugins)
}

/// The folder whose `.uplugin` is `path`, and the reference its name gives.
fn plugin_folder(path: &str) -> Option<(&str, &str)> {
    let (root, name) = path
        .rfind('/')
        .map_or(("", path), |at| path.split_at(at + 1));
    let reference = name.strip_suffix(".uplugin")?;
    // macOS writes `._SML.uplugin` beside a file it copies.
    (!reference.is_empty() && !reference.starts_with('.')).then_some((root, reference))
}

/// The targets the files of the plugin in `root` are made for: all of them when
/// none is one's own.
fn made_for(paths: &[&str], root: &str) -> Targets {
    let mut targets = [false; TARGETS.len()];
    for path in paths.iter().filter_map(|path| path.strip_prefix(root)) {
        let parts: Vec<&str> = path.split('/').collect();
        let folder = match parts[..] {
            ["Content", "Paks", folder, _, ..] => folder,
            ["Binaries", "Linux", _, ..] => "LinuxServer",
            ["Binaries", "Win64", file, ..] if file.starts_with("FactoryServer-") => {
                "WindowsServer"
            }
            ["Binaries", "Win64", file, ..]
                if file.starts_with("FactoryGameSteam-") || file.starts_with("FactoryGameEGS-") =>
            {
                "Windows"
            }
            _ => continue,
        };
        if let Some(at) = TARGETS.iter().position(|target| target.folder == folder) {
            targets[at] = true;
        }
    }
    if targets.contains(&true) {
        targets
    } else {
        [true; TARGETS.len()]
    }
}

/// What an archive for the targets `covered` needs; nothing when it has them all.
/// The note completes `<mod> needs`.
fn need(covered: Targets) -> Option<Value> {
    let titles = |has: bool| {
        let titles = TARGETS.iter().zip(covered).filter(|(_, it)| *it == has);
        let titles: Vec<&str> = titles.map(|(target, _)| target.title).collect();
        titles.join(" or ")
    };
    let builds = TARGETS.iter().zip(covered).filter(|(_, it)| *it);
    let builds: Vec<&str> = builds.map(|(target, _)| target.build).collect();
    (builds.len() < TARGETS.len()).then(|| {
        json!({
            "when": [{ BUILD: builds }],
            "note": format!("{}: its file is not for {}", titles(true), titles(false)),
        })
    })
}

/// The files of `plugin`, each with where it lands.
fn placed(paths: &[&str], plugin: &Plugin<'_>) -> Vec<Value> {
    let folder = match plugin.says.is_feature {
        true => format!("{FEATURES}/{}", plugin.reference),
        false => plugin.reference.to_owned(),
    };
    paths
        .iter()
        .filter(|path| !is_left_out(path))
        .filter_map(|path| {
            let rest = path.strip_prefix(plugin.root)?;
            Some(json!({ "file": path, "to": format!("{folder}/{rest}") }))
        })
        .collect()
}

/// `name` at the versions of `range`; the name alone when that takes them all, or
/// umodm cannot read it.
fn needed(name: &str, range: Option<&Range>) -> String {
    match range.and_then(Range::inside) {
        Some(inside) => format!("{name}@{inside}"),
        None => name.to_owned(),
    }
}

/// The plugin `reference` as umodm knows it, after the site mods come from: a
/// name without spaces or `@` (SPEC §12 `provides`), those written as an address
/// has them.
fn known_as(reference: &str) -> String {
    let mut out = String::from("ficsit/");
    for c in reference.chars() {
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

fn push(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}

fn depth(root: &str) -> usize {
    root.matches('/').count()
}

/// Whether a file is its author's machine's, not the mod's.
fn is_left_out(path: &str) -> bool {
    path.split('/')
        .any(|part| part.starts_with(".git") || matches!(part, "__MACOSX" | ".DS_Store"))
}

/// Whether a file beside the plugins is for people to read.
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

    /// The mod of `files`, those with a text being read.
    fn read(files: &[(&str, &str)]) -> Result<Option<Value>, String> {
        let paths: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
        compile(&paths, &|path| {
            let file = files.iter().find(|(own, _)| *own == path);
            file.map(|(_, text)| text.as_bytes())
        })
    }

    fn made(files: &[(&str, &str)]) -> Value {
        read(files).unwrap().unwrap()
    }

    fn landed(files: &Value) -> Vec<&str> {
        let files = files.as_array().unwrap().iter();
        files.map(|file| file["to"].as_str().unwrap()).collect()
    }

    const PLAIN: &str = "{ \"SemVersion\": \"1.0.0\" }";

    #[test]
    fn a_plugin_lands_in_the_folder_of_its_reference() {
        let says = "{ \"FriendlyName\": \"Made Up: Lamps\", \"SemVersion\": \"1.2.0\",
            \"GameVersion\": \">=520140\", \"Plugins\": [
                { \"Name\": \"SML\", \"SemVersion\": \"^3.12.0\", \"Enabled\": true },
                { \"Name\": \"Cables\", \"SemVersion\": \"*\" } ] }";
        let made = made(&[
            ("Lamps-main/Lamps.uplugin", says),
            ("Lamps-main/Resources/Icon128.png", ""),
            ("Lamps-main/Extra/Inner.uplugin", "not read"),
            ("Lamps-main/.gitignore", ""),
            ("Lamps-main/.DS_Store", ""),
            ("__MACOSX/Lamps-main/._Lamps.uplugin", "not read"),
            ("readme.txt", ""),
            ("install.bat", ""),
            ("extra/a.exe", ""),
        ]);
        assert_eq!(
            made,
            json!({
                "id": "made-up-lamps", "name": "Made Up: Lamps",
                "files": [
                    { "file": "Lamps-main/Lamps.uplugin", "to": "Lamps/Lamps.uplugin" },
                    { "file": "Lamps-main/Resources/Icon128.png", "to": "Lamps/Resources/Icon128.png" },
                    { "file": "Lamps-main/Extra/Inner.uplugin", "to": "Lamps/Extra/Inner.uplugin" },
                ],
                "provides": ["ficsit/Lamps@1.2.0"],
                "depends": ["ficsit/SML@>=3.12.0 <4.0.0-", "ficsit/Cables", "satisfactory@>=520140"],
                "titles": { "ficsit/SML": "SML", "ficsit/Cables": "Cables" },
                "notes": ["not installed: install.bat and 1 other file"],
            })
        );
    }

    #[test]
    fn a_feature_of_the_game_lands_with_the_others() {
        let made = made(&[
            ("Lamps.uplugin", "{ \"GameFeature\": true, \"Version\": 2 }"),
            ("Content/Lamps.pak", ""),
        ]);
        let to = [
            "GameFeatures/Lamps/Lamps.uplugin",
            "GameFeatures/Lamps/Content/Lamps.pak",
        ];
        assert_eq!(landed(&made["files"]), to);
        assert_eq!(
            (&made["name"], &made["id"]),
            (&json!("Lamps"), &json!("lamps"))
        );
        assert_eq!(made["provides"], json!(["ficsit/Lamps@2"]));
    }

    #[test]
    fn a_name_umodm_cannot_use_leaves_the_reference() {
        let says = "{ \"FriendlyName\": \"\u{706f}\", \"SemVersion\": \"one\" }";
        let made = made(&[("My Lamps.uplugin", says)]);
        assert_eq!(made["name"], "\u{706f}");
        assert_eq!(made["id"], "my-lamps");
        assert_eq!(made["provides"], json!(["ficsit/My%20Lamps"]));
    }

    #[test]
    fn a_folder_for_each_build_is_an_option_for_it() {
        let all = [
            ("LinuxServer/Lamps.uplugin", PLAIN),
            ("LinuxServer/Binaries/Linux/libFactoryServer-Lamps.so", ""),
            ("Windows/Lamps.uplugin", PLAIN),
            ("Windows/Config/Lamps.ini", ""),
            ("WindowsServer/Lamps.uplugin", PLAIN),
        ];
        let whole = made(&all);
        assert_eq!(whole["files"], json!([]));
        assert_eq!(whole["fact"], json!([{ "id": "build", "build": true }]));
        assert_eq!(whole["provides"], json!(["ficsit/Lamps@1.0.0"]));
        assert!(whole.get("need").is_none());
        let options = whole["option"].as_array().unwrap();
        let ids: Vec<&Value> = options.iter().map(|option| &option["id"]).collect();
        assert_eq!(ids, ["Windows", "WindowsServer", "LinuxServer"]);
        assert_eq!(options[0]["when"], json!([{ "build": ["windows"] }]));
        assert_eq!(
            landed(&options[0]["files"]),
            ["Lamps/Lamps.uplugin", "Lamps/Config/Lamps.ini"]
        );
        assert_eq!(options[2]["when"], json!([{ "build": ["linux-server"] }]));

        let two = made(&all[..4]);
        assert_eq!(two["option"].as_array().unwrap().len(), 2);
        assert_eq!(
            two["need"],
            json!([{
                "when": [{ "build": ["windows", "linux-server"] }],
                "note": "the game or a Linux server: its file is not for a Windows server",
            }])
        );
    }

    #[test]
    fn files_of_one_build_say_which_it_is_for() {
        let builds = |files: &[&str]| {
            let mut all = vec![("Lamps/Lamps.uplugin", PLAIN)];
            all.extend(files.iter().map(|file| (*file, "")));
            let made = made(&all);
            assert!(made.get("option").is_none());
            assert_eq!(made["files"].as_array().unwrap().len(), all.len());
            assert_eq!(made.get("fact").is_some(), made.get("need").is_some());
            made.get("need")
                .map(|need| need[0]["when"][0]["build"].clone())
        };
        let windows = Some(json!(["windows"]));
        assert_eq!(builds(&["Lamps/Content/Paks/Windows/Lamps.pak"]), windows);
        assert_eq!(
            builds(&["Lamps/Binaries/Win64/FactoryGameSteam-Lamps-Win64-Shipping.dll"]),
            windows
        );
        assert_eq!(
            builds(&["Lamps/Binaries/Win64/FactoryGameEGS-Lamps.dll"]),
            windows
        );
        assert_eq!(
            builds(&["Lamps/Binaries/Win64/FactoryServer-Lamps-Win64-Shipping.dll"]),
            Some(json!(["windows-server"]))
        );
        assert_eq!(
            builds(&["Lamps/Binaries/Linux/libFactoryServer-Lamps.so"]),
            Some(json!(["linux-server"]))
        );
        // Files that are no build's, and those of all three.
        assert_eq!(
            builds(&["Lamps/Config/Windows/a.ini", "Lamps/Binaries/Win64/a.dll"]),
            None
        );
        assert_eq!(
            builds(&[
                "Lamps/Content/Paks/Windows/a.pak",
                "Lamps/Content/Paks/WindowsServer/a.pak",
                "Lamps/Content/Paks/LinuxServer/a.pak",
            ]),
            None
        );
    }

    #[test]
    fn several_plugins_all_install() {
        let made = made(&[
            (
                "Mods/Lamps/Lamps.uplugin",
                "{ \"SemVersion\": \"1.0.0\", \"Plugins\": [
                { \"Name\": \"cables\", \"SemVersion\": \"^9.0.0\" },
                { \"Name\": \"SML\", \"SemVersion\": \"^3.0.0\" } ] }",
            ),
            (
                "Mods/GameFeatures/Cables/Cables.uplugin",
                "{ \"GameFeature\": true, \"Plugins\": [
                { \"Name\": \"SML\", \"SemVersion\": \"^3.0.0\" } ] }",
            ),
            ("Mods/Lamps/Content/Paks/Windows/a.pak", ""),
        ]);
        assert_eq!((&made["name"], &made["id"]), (&json!(""), &json!("")));
        assert_eq!(
            made["provides"],
            json!(["ficsit/Lamps@1.0.0", "ficsit/Cables"])
        );
        assert_eq!(made["depends"], json!(["ficsit/SML@>=3.0.0 <4.0.0-"]));
        assert_eq!(
            landed(&made["files"]),
            [
                "Lamps/Lamps.uplugin",
                "Lamps/Content/Paks/Windows/a.pak",
                "GameFeatures/Cables/Cables.uplugin",
            ]
        );
        assert_eq!(made["need"][0]["when"], json!([{ "build": ["windows"] }]));
    }

    #[test]
    fn copies_of_a_plugin_are_for_a_build_each() {
        let windows = ("a/Lamps.uplugin", PLAIN);
        let linux = ("b/Lamps.uplugin", "{ \"SemVersion\": \"1.1.0\" }");
        let made = made(&[
            windows,
            ("a/Content/Paks/Windows/a.pak", ""),
            linux,
            ("b/Content/Paks/LinuxServer/a.pak", ""),
        ]);
        assert_eq!(made["option"][1]["id"], "LinuxServer");
        assert_eq!(made["option"][1]["files"][0]["file"], "b/Lamps.uplugin");
        assert_eq!(made["provides"], json!(["ficsit/Lamps"]));
        let error = read(&[windows, linux]).unwrap_err();
        assert!(error.contains("two copies of Lamps"), "{error}");
        let error = read(&[
            windows,
            ("a/Content/Paks/Windows/a.pak", ""),
            ("b/Cables.uplugin", PLAIN),
            ("b/Content/Paks/LinuxServer/a.pak", ""),
        ]);
        assert!(error.unwrap_err().contains("different builds"));
    }

    #[test]
    fn an_optional_mod_conflicts_at_the_versions_it_must_not_have() {
        let made = made(&[(
            "Lamps.uplugin",
            "{ \"Plugins\": [
                { \"Name\": \"Paint\", \"SemVersion\": \"^1.2.0\", \"Optional\": true },
                { \"Name\": \"Any\", \"SemVersion\": \">=0.0.0\", \"Optional\": true },
                { \"Name\": \"Bare\", \"Optional\": true } ] }",
        )]);
        assert_eq!(
            made["conflicts"],
            json!(["ficsit/Paint@<1.2.0 || >=2.0.0-"])
        );
        assert!(made.get("depends").is_none() && made.get("titles").is_none());
    }

    #[test]
    fn a_range_umodm_cannot_read_takes_any_version_and_says_so() {
        let made = made(&[(
            "Lamps.uplugin",
            "{ \"GameVersion\": \"new\", \"Plugins\": [
                { \"Name\": \"SML\", \"SemVersion\": \"latest\" } ] }",
        )]);
        assert_eq!(made["depends"], json!(["ficsit/SML", "satisfactory"]));
        assert_eq!(
            made["notes"],
            json!([
                "any version of SML is accepted: umodm cannot read \"latest\"",
                "any version of Satisfactory is accepted: umodm cannot read \"new\"",
            ])
        );
    }

    #[test]
    fn what_is_no_mod_is_told_apart() {
        assert_eq!(read(&[("a.pak", ""), ("readme.txt", "")]), Ok(None));
        let installer = [("Lamps.uplugin", PLAIN), ("fomod/ModuleConfig.xml", "")];
        assert_eq!(read(&installer), Ok(None));
        // One deeper than `reads` goes has no bytes.
        assert_eq!(compile(&["a/b/c/d/Lamps.uplugin"], &|_| None), Ok(None));
        let error = read(&[("a/Lamps.uplugin", "{")]).unwrap_err();
        assert!(
            error.starts_with("a/Lamps.uplugin: invalid JSON"),
            "{error}"
        );
    }
}
