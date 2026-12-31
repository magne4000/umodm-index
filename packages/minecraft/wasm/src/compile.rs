//! The mod a jar is, from what it and the jars inside it declare.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::declared::{self, Declared};
use crate::versions::{Asks, numbers};
use crate::zip::{self, Entry, Ranges, Unread};

/// How deep jars inside jars are read.
const DEEPEST: usize = 6;

/// The most the jars inside one jar may weigh together: umodm reads at most
/// 256 MiB for one mod (umodm's PLUGINS.md §7.1).
const INSIDE: u64 = 192 << 20;

/// The files that say which loader a jar is for.
const FABRIC: &str = "fabric.mod.json";
const QUILT: &str = "quilt.mod.json";
const NEOFORGE: &str = "META-INF/neoforge.mods.toml";
const FORGE: &str = "META-INF/mods.toml";

const FILES: [(&str, &str); 4] = [
    (FABRIC, "fabric"),
    (QUILT, "quilt"),
    (NEOFORGE, "neoforge"),
    (FORGE, "forge"),
];

const MANIFEST: &str = "META-INF/MANIFEST.MF";
const JARJAR: &str = "META-INF/jarjar/metadata.json";

/// What one jar declares.
#[derive(Clone, Debug, Default)]
pub struct Jar {
    /// The loaders whose files it has.
    loaders: Vec<&'static str>,
    /// The mods it is: several in one jar of Forge or NeoForge.
    declared: Vec<Declared>,
    /// The mods inside it.
    inside: Vec<Declared>,
    notes: Vec<String>,
}

/// Reads the jar in `file`. While a range is asked for, what it returns is
/// thrown away and it is called again.
pub fn read(file: &Ranges<'_>) -> Jar {
    let mut jar = Jar::default();
    match zip::entries(file) {
        Ok(entries) => {
            jar.loaders = loaders(&entries);
            jar.declared = own(file, &entries, &mut jar.notes);
            inside(
                file,
                &entries,
                &jar.declared,
                0,
                &mut jar.inside,
                &mut jar.notes,
            );
            if jar.loaders.is_empty() {
                // It only holds others, and runs where they do.
                let held: BTreeSet<&str> = jar.inside.iter().map(|held| held.loader).collect();
                jar.loaders = held
                    .into_iter()
                    .filter(|loader| !loader.is_empty())
                    .collect();
            }
        }
        Err(Unread::Pending) => {}
        Err(Unread::Bad(why)) => jar.notes.push(format!("the jar could not be read: {why}")),
    }
    jar
}

fn loaders(entries: &[Entry]) -> Vec<&'static str> {
    let has = |name: &str| entries.iter().any(|entry| entry.name == name);
    FILES
        .into_iter()
        .filter(|(file, _)| has(file))
        .map(|(_, loader)| loader)
        .collect()
}

/// What the jar's own files declare: Fabric's, which Quilt reads too, or
/// Quilt's, then NeoForge's and Forge's. A jar of Forge's or NeoForge's may have
/// none and only hold others.
fn own(file: &Ranges<'_>, entries: &[Entry], notes: &mut Vec<String>) -> Vec<Declared> {
    let get = |name: &str| {
        let entry = entries.iter().find(|entry| entry.name == name)?;
        Some(zip::bytes(file, entry))
    };
    let jarjar = || match get(JARJAR) {
        Some(Ok(list)) => declared::jarjar(&list),
        _ => Vec::new(),
    };
    let mut all: Vec<Declared> = Vec::new();
    let mut pending = false;
    for (name, loader) in FILES {
        if name == QUILT && all.iter().any(|own| own.loader == "fabric") {
            continue;
        }
        let Some(bytes) = get(name) else {
            continue;
        };
        // Asked for together.
        let beside = matches!(name, NEOFORGE | FORGE).then(|| (get(MANIFEST), jarjar()));
        let declared = match bytes {
            Err(Unread::Pending) => {
                pending = true;
                continue;
            }
            Err(Unread::Bad(why)) => Err(why.to_owned()),
            Ok(bytes) => match (name, beside) {
                (FABRIC, _) => declared::fabric(&bytes).map(|own| vec![own]),
                (QUILT, _) => declared::quilt(&bytes).map(|own| vec![own]),
                (_, beside) => {
                    let (manifest, jars) = beside.unwrap_or_default();
                    let built = manifest
                        .and_then(Result::ok)
                        .and_then(|bytes| declared::manifest(&bytes));
                    declared::forge(&bytes, built.as_deref()).map(|mut mods| {
                        mods[0].jars = jars;
                        mods
                    })
                }
            },
        };
        match declared {
            Ok(mut declared) => {
                for own in &mut declared {
                    own.loader = loader;
                }
                all.extend(declared);
            }
            Err(why) => notes.push(format!("{name} could not be read: {why}")),
        }
    }
    if pending {
        return Vec::new();
    }
    if !all.is_empty() {
        return all;
    }
    match jarjar() {
        jars if jars.is_empty() => Vec::new(),
        jars => vec![Declared {
            jars,
            ..Declared::default()
        }],
    }
}

/// Adds to `found` what the jars `declared` lists declare, and those inside
/// them.
fn inside(
    file: &Ranges<'_>,
    entries: &[Entry],
    declared: &[Declared],
    depth: usize,
    found: &mut Vec<Declared>,
    notes: &mut Vec<String>,
) {
    if depth == DEEPEST {
        return;
    }
    // Two loaders' files may list the same ones.
    let jars: BTreeSet<&String> = declared.iter().flat_map(|own| &own.jars).collect();
    let listed: Vec<&Entry> = jars
        .into_iter()
        .filter_map(|jar| entries.iter().find(|entry| entry.name == *jar))
        .collect();
    if listed.iter().map(|entry| entry.packed()).sum::<u64>() > INSIDE {
        notes.push(
            "the mods included in the jar were not checked because they are too large".to_owned(),
        );
        return;
    }
    // Every one is asked for before any is waited for.
    let read: Vec<_> = listed
        .into_iter()
        .map(|entry| zip::bytes(file, entry))
        .collect();
    for bytes in read.into_iter().flatten() {
        zip::whole(&bytes, |jar| {
            // A library that is no mod declares nothing.
            let Ok(entries) = zip::entries(jar) else {
                return;
            };
            let declared = own(jar, &entries, &mut Vec::new());
            inside(jar, &entries, &declared, depth + 1, found, notes);
            found.extend(declared);
        });
    }
}

/// The mod, as umodm reads it (umodm's SPEC §12 `[[mod]]`).
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Compiled {
    id: String,
    name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    side: String,
    files: Vec<String>,
    loaders: Vec<&'static str>,
    provides: Vec<String>,
    depends: Vec<String>,
    conflicts: Vec<String>,
    notes: Vec<String>,
}

/// The mod `jars` are, each named by its file; none when no jar has a
/// loader's file.
pub fn compile(jars: Vec<(String, Jar)>) -> Option<Compiled> {
    if jars.iter().all(|(_, jar)| jar.loaders.is_empty()) {
        return None;
    }
    let mut compiled = Compiled {
        id: String::new(),
        name: String::new(),
        side: String::new(),
        files: Vec::new(),
        loaders: Vec::new(),
        provides: Vec::new(),
        depends: Vec::new(),
        conflicts: Vec::new(),
        notes: Vec::new(),
    };
    let single = jars.len() == 1;
    let mut provided = BTreeSet::new();
    let mut names: BTreeSet<String> = BTreeSet::new();
    for (file, jar) in jars {
        compiled.files.push(file);
        // Several jars run where each of them does.
        if compiled.files.len() == 1 {
            compiled.loaders = jar.loaders;
        } else {
            compiled
                .loaders
                .retain(|loader| jar.loaders.contains(loader));
        }
        compiled.notes.extend(jar.notes);
        if single && let Some(first) = jar.declared.first() {
            compiled.id = folder(&format!("{}-{}", first.id, first.version));
            compiled.name.clone_from(&first.name);
            compiled.side.clone_from(&first.side);
        }
        for declared in jar.declared.iter().chain(&jar.inside) {
            let named = std::iter::once((&declared.id, &declared.version)).chain(
                declared
                    .provides
                    .iter()
                    .map(|(id, version)| (id, version.as_ref().unwrap_or(&declared.version))),
            );
            for (id, version) in named {
                if is_name(id) {
                    names.insert(id.clone());
                    provided.insert(match numbers(version) {
                        Some(_) if !version.contains(char::is_whitespace) => {
                            format!("{id}@{version}")
                        }
                        _ => id.clone(),
                    });
                }
            }
        }
        let several = jar
            .declared
            .iter()
            .any(|own| own.loader != jar.declared[0].loader);
        for own in jar.declared {
            // Each loader reads its own file.
            let on = if several {
                format!("[{}] ", own.loader)
            } else {
                String::new()
            };
            let asked = |asks: Vec<(String, Asks)>| {
                asks.into_iter()
                    .filter(|(id, _)| is_name(id))
                    .map(|(id, asks)| match asks {
                        Asks::Any => format!("{on}{id}"),
                        Asks::This(requirement) => format!("{on}{id}@{requirement}"),
                    })
            };
            let sided = own.sided.iter().filter(|(id, _)| !names.contains(id));
            let sided = sided.map(|(id, side)| format!("on the {side}, the mod also needs {id}"));
            for note in sided.chain(own.notes) {
                if !compiled.notes.contains(&note) {
                    compiled.notes.push(note);
                }
            }
            compiled.depends.extend(asked(own.depends));
            compiled.conflicts.extend(asked(own.breaks));
        }
    }
    compiled.provides = provided.into_iter().collect();
    Some(compiled)
}

/// Whether umodm takes `id` as a name.
fn is_name(id: &str) -> bool {
    !id.is_empty() && !id.contains(|c: char| c.is_whitespace() || c == '@')
}

/// `text` as a library id, which names a folder.
fn folder(text: &str) -> String {
    let plain: String = text
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    plain.trim_matches(['.', '-']).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jar(files: &[(&str, &[u8])]) -> Jar {
        zip::whole(&zip::write(files), read)
    }

    fn compiled(file: &str, files: &[(&str, &[u8])]) -> Compiled {
        compile(vec![(file.to_owned(), jar(files))]).unwrap()
    }

    #[test]
    fn a_fabric_mod_gives_its_ids_its_needs_and_the_mods_inside_it() {
        let deep = zip::write(&[(FABRIC, br#"{"id":"deep","version":"not a version"}"#)]);
        let inner = zip::write(&[
            (
                FABRIC,
                br#"{"id":"glow","version":"2.1.0+a","provides":["shine"],"jars":[{"file":"deep.jar"}],"depends":{"unread":"*"}}"#,
            ),
            ("deep.jar", &deep),
        ]);
        let library = zip::write(&[("a.class", b"")]);
        let lamps = compiled(
            "lamps.jar",
            &[
                (
                    FABRIC,
                    b"{\"schemaVersion\":1,\"id\":\"lamps\",\"version\":\"1.4.0-beta.1\",\"name\":\"Lamps\",
                    \"description\":\"two\nlines\",\"environment\":\"client\",
                    \"depends\":{\"minecraft\":\"~1.21.1\",\"fabric-api\":\"*\",\"sodium\":[\"0.6.x\",\">=0.8\"]},
                    \"breaks\":{\"optifabric\":\"*\"},
                    \"jars\":[{\"file\":\"META-INF/jars/glow.jar\"},{\"file\":\"META-INF/jars/lib.jar\"},{\"file\":\"gone.jar\"}]}",
                ),
                ("META-INF/jars/glow.jar", &inner),
                ("META-INF/jars/lib.jar", &library),
            ],
        );
        assert_eq!(lamps.id, "lamps-1.4.0-beta.1");
        assert_eq!(
            (lamps.name.as_str(), lamps.side.as_str()),
            ("Lamps", "client")
        );
        assert_eq!(lamps.loaders, ["fabric"]);
        assert_eq!(
            lamps.provides,
            [
                "deep",
                "glow@2.1.0+a",
                "lamps@1.4.0-beta.1",
                "shine@2.1.0+a"
            ]
        );
        assert_eq!(
            lamps.depends,
            [
                "fabric-api",
                "minecraft@>=1.21.1 <1.22-",
                "sodium@>=0.6- <0.7- || >=0.8",
            ]
        );
        assert_eq!(lamps.conflicts, ["optifabric"]);
        assert!(lamps.notes.is_empty(), "{:?}", lamps.notes);
    }

    #[test]
    fn a_quilt_mod_reads_as_its_specification_says() {
        let gears = compiled(
            "gears.jar",
            &[(
                QUILT,
                br#"{"schema_version":1,"quilt_loader":{"group":"a.b","id":"gears","version":"3.0.0",
                "metadata":{"name":"Gears"},
                "provides":["a.b:cogs",{"id":"wheels","version":"9"}],
                "depends":["quilt_loader",{"id":"minecraft","versions":">=1.21"},
                  {"id":"a:lib","versions":"1.2.0"},{"id":"maybe","optional":true},
                  {"id":"both","versions":{"all":[">=1","<3"]}},
                  ["left",{"id":"right"}]],
                "breaks":[{"id":"rust","versions":["1.x",">=4"]}]},
                "minecraft":{"environment":"dedicated_server"}}"#,
            )],
        );
        assert_eq!(gears.loaders, ["quilt"]);
        assert_eq!(gears.side, "server");
        assert_eq!(gears.provides, ["cogs@3.0.0", "gears@3.0.0", "wheels@9"]);
        assert_eq!(
            gears.depends,
            [
                "quilt_loader",
                "minecraft@>=1.21",
                "lib@>=1.2.0 <2-",
                "both@>=1 <3",
            ]
        );
        assert_eq!(gears.conflicts, ["rust@>=1- <2- || >=4"]);
        assert_eq!(gears.notes.len(), 1);
    }

    #[test]
    fn a_neoforge_mod_gives_each_mod_of_its_jar() {
        let toml = br#"
            modLoader = "javafml"
            loaderVersion = "[4,)"
            license = "MIT"
            [[mods]]
            modId = "lamps"
            version = "${file.jarVersion}"
            displayName = "Lamps"
            description = '''
            two
            lines'''
            [[mods]]
            modId = "lamps_api"
            version = "2.0"
            provides = ["lights-api"]
            [[dependencies.lamps]]
            modId = "neoforge"
            type = "required"
            versionRange = "[21.1.80,)"
            side = "CLIENT"
            [[dependencies.lamps]]
            modId = "glow"
            mandatory = true
            versionRange = "[1.21-3,1.22)"
            [[dependencies.lamps]]
            modId = "maybe"
            mandatory = false
            [[dependencies.lamps]]
            modId = "rust"
            type = "incompatible"
            versionRange = "(,2.0)"
            [[dependencies.lamps]]
            modId = "menu"
            type = "required"
            side = "CLIENT"
            [[dependencies.lamps]]
            modId = "shine"
            type = "required"
            side = "CLIENT"
            [[dependencies.lamps_api]]
            modId = "minecraft"
            type = "required"
            versionRange = "[1.21.1]""#;
        let inner = zip::write(&[(NEOFORGE, b"[[mods]]\nmodId=\"shine\"\nversion=\"3\"")]);
        let files: [(&str, &[u8]); 4] = [
            (NEOFORGE, toml),
            (
                MANIFEST,
                b"Manifest-Version: 1.0\r\nImplementation-Version: 1.4.0\r\n",
            ),
            (
                JARJAR,
                br#"{"jars":[{"path":"META-INF/jarjar/shine.jar"}]}"#,
            ),
            ("META-INF/jarjar/shine.jar", &inner),
        ];
        let lamps = compiled("lamps.jar", &files);
        assert_eq!(
            (lamps.id.as_str(), lamps.name.as_str()),
            ("lamps-1.4.0", "Lamps")
        );
        assert_eq!(lamps.loaders, ["neoforge"]);
        assert_eq!(
            lamps.provides,
            ["lamps@1.4.0", "lamps_api@2.0", "lights-api@2.0", "shine@3"]
        );
        assert_eq!(
            lamps.depends,
            [
                "neoforge@>=21.1.80",
                "glow@>=1.21-3 <1.22",
                "minecraft@=1.21.1"
            ]
        );
        assert_eq!(lamps.conflicts, ["rust@<2.0"]);
        assert_eq!(lamps.notes, ["on the client, the mod also needs menu"]);

        // For two loaders at once, each with needs of its own.
        let mut both = files.to_vec();
        both.push((
            FABRIC,
            br#"{"id":"lamps","version":"1.4.0","depends":{"fabricloader":"*"}}"#,
        ));
        let lamps = compiled("lamps.jar", &both);
        assert_eq!(lamps.loaders, ["fabric", "neoforge"]);
        assert_eq!(
            lamps.depends,
            [
                "[fabric] fabricloader",
                "[neoforge] neoforge@>=21.1.80",
                "[neoforge] glow@>=1.21-3 <1.22",
                "[neoforge] minecraft@=1.21.1"
            ]
        );
        assert_eq!(lamps.conflicts, ["[neoforge] rust@<2.0"]);
        assert_eq!(
            lamps.provides,
            ["lamps@1.4.0", "lamps_api@2.0", "lights-api@2.0", "shine@3"]
        );
        assert_eq!(lamps.notes, ["on the client, the mod also needs menu"]);
    }

    #[test]
    fn a_jar_that_only_holds_others_is_what_they_are() {
        let inner = zip::write(&[(NEOFORGE, b"[[mods]]\nmodId=\"shine\"\nversion=\"3\"")]);
        let outer = compiled(
            "shine-standalone.jar",
            &[
                (
                    JARJAR,
                    br#"{"jars":[{"path":"META-INF/jarjar/shine.jar"}]}"#,
                ),
                ("META-INF/jarjar/shine.jar", &inner),
            ],
        );
        assert_eq!(outer.loaders, ["neoforge"]);
        assert_eq!(outer.provides, ["shine@3"]);
        assert!(outer.id.is_empty(), "umodm names it after its file");
    }

    #[test]
    fn a_jar_says_its_loader_or_nothing() {
        let forge = compiled("old.jar", &[(FORGE, b"")]);
        assert_eq!(forge.loaders, ["forge"]);
        assert!(forge.id.is_empty(), "umodm names it after its file");
        assert_eq!(
            forge.notes,
            ["META-INF/mods.toml could not be read: it lists no mod"]
        );
        assert_eq!(
            compile(vec![("lib.jar".into(), jar(&[("a.class", b"")]))]),
            None
        );
        let broken = compiled("bad.jar", &[(FABRIC, b"{")]);
        assert_eq!(broken.notes.len(), 1);
        assert_eq!(broken.loaders, ["fabric"]);
        let not_zip = zip::whole(b"plain", read);
        assert!(not_zip.loaders.is_empty() && not_zip.notes.len() == 1);
    }

    #[test]
    fn ranges_are_asked_for_until_the_jar_is_read() {
        let inner = zip::write(&[(FABRIC, br#"{"id":"inner","version":"1"}"#)]);
        // Larger than the end record and its comment, so the table is read
        // by itself.
        let filler: Vec<u8> = (0..200_000u32)
            .flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes())
            .collect();
        let bytes = zip::write(&[
            (
                FABRIC,
                br#"{"id":"outer","version":"1","jars":[{"file":"i.jar"}]}"#,
            ),
            ("i.jar", &inner),
            ("filler", &filler),
        ]);
        let mut have: Vec<(u64, u64)> = Vec::new();
        for round in 1.. {
            let asked = std::cell::RefCell::new(Vec::new());
            let read_at = |offset: u64, length: u64| {
                if have.contains(&(offset, length)) {
                    let start = offset as usize;
                    let end = (start + length as usize).min(bytes.len());
                    return Some(bytes[start..end].to_vec());
                }
                asked.borrow_mut().push((offset, length));
                None
            };
            let jar = read(&Ranges {
                size: bytes.len() as u64,
                read: &read_at,
            });
            let asked = asked.into_inner();
            if asked.is_empty() {
                assert_eq!(jar.inside.len(), 1);
                assert!(round <= 5, "{round} rounds");
                break;
            }
            have.extend(asked);
        }
    }
}
