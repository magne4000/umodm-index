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
const OTHERS: [(&str, &str); 2] = [
    ("META-INF/neoforge.mods.toml", "neoforge"),
    ("META-INF/mods.toml", "forge"),
];

/// What one jar declares.
#[derive(Clone, Debug, Default)]
pub struct Jar {
    /// The loaders whose files it has.
    loaders: Vec<&'static str>,
    declared: Option<Declared>,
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
            if let Some(declared) = &jar.declared {
                inside(file, &entries, declared, 0, &mut jar.inside, &mut jar.notes);
            }
        }
        Err(Unread::Pending) => {}
        Err(Unread::Bad(why)) => jar.notes.push(format!("umodm did not read the jar: {why}")),
    }
    jar
}

fn loaders(entries: &[Entry]) -> Vec<&'static str> {
    let has = |name: &str| entries.iter().any(|entry| entry.name == name);
    [(FABRIC, "fabric"), (QUILT, "quilt")]
        .into_iter()
        .chain(OTHERS)
        .filter(|(file, _)| has(file))
        .map(|(_, loader)| loader)
        .collect()
}

/// What the jar's own file declares: Fabric's, which Quilt reads too, else
/// Quilt's.
fn own(file: &Ranges<'_>, entries: &[Entry], notes: &mut Vec<String>) -> Option<Declared> {
    for (name, parse) in [
        (FABRIC, declared::fabric as fn(&[u8]) -> Result<Declared, String>),
        (QUILT, declared::quilt),
    ] {
        let Some(entry) = entries.iter().find(|entry| entry.name == name) else {
            continue;
        };
        let declared = match zip::bytes(file, entry) {
            Ok(bytes) => parse(&bytes),
            Err(Unread::Pending) => return None,
            Err(Unread::Bad(why)) => Err(why.to_owned()),
        };
        match declared {
            Ok(declared) => return Some(declared),
            Err(why) => notes.push(format!("umodm did not read its {name}: {why}")),
        }
    }
    None
}

/// Adds to `found` what the jars `declared` lists declare, and those inside
/// them.
fn inside(
    file: &Ranges<'_>,
    entries: &[Entry],
    declared: &Declared,
    depth: usize,
    found: &mut Vec<Declared>,
    notes: &mut Vec<String>,
) {
    if depth == DEEPEST {
        return;
    }
    let listed: Vec<&Entry> = declared
        .jars
        .iter()
        .filter_map(|jar| entries.iter().find(|entry| entry.name == *jar))
        .collect();
    if listed.iter().map(|entry| entry.packed()).sum::<u64>() > INSIDE {
        notes.push("the jars inside it are too large for umodm to read".to_owned());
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
            if let Some(declared) = own(jar, &entries, &mut Vec::new()) {
                inside(jar, &entries, &declared, depth + 1, found, notes);
                found.push(declared);
            }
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
    for (file, jar) in jars {
        compiled.files.push(file);
        // Several jars run where each of them does.
        if compiled.files.len() == 1 {
            compiled.loaders = jar.loaders;
        } else {
            compiled.loaders.retain(|loader| jar.loaders.contains(loader));
        }
        compiled.notes.extend(jar.notes);
        let Some(own) = jar.declared else {
            continue;
        };
        if single {
            compiled.id = folder(&format!("{}-{}", own.id, own.version));
            compiled.name.clone_from(&own.name);
            compiled.side.clone_from(&own.side);
        }
        for declared in std::iter::once(&own).chain(&jar.inside) {
            let named = std::iter::once((&declared.id, &declared.version)).chain(
                declared
                    .provides
                    .iter()
                    .map(|(id, version)| (id, version.as_ref().unwrap_or(&declared.version))),
            );
            for (id, version) in named {
                if is_name(id) {
                    provided.insert(match numbers(version) {
                        Some(_) if !version.contains(char::is_whitespace) => {
                            format!("{id}@{version}")
                        }
                        _ => id.clone(),
                    });
                }
            }
        }
        let asked = |asks: Vec<(String, Asks)>| {
            asks.into_iter()
                .filter(|(id, _)| is_name(id))
                .map(|(id, asks)| match asks {
                    Asks::Any => id,
                    Asks::This(requirement) => format!("{id}@{requirement}"),
                })
        };
        compiled.depends.extend(asked(own.depends));
        compiled.conflicts.extend(asked(own.breaks));
        compiled.notes.extend(own.notes);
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
                ("META-INF/neoforge.mods.toml", b""),
            ],
        );
        assert_eq!(lamps.id, "lamps-1.4.0-beta.1");
        assert_eq!((lamps.name.as_str(), lamps.side.as_str()), ("Lamps", "client"));
        assert_eq!(lamps.loaders, ["fabric", "neoforge"]);
        assert_eq!(
            lamps.provides,
            ["deep", "glow@2.1.0+a", "lamps@1.4.0-beta.1", "shine@2.1.0+a"]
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
    fn a_jar_says_its_loader_or_nothing() {
        let forge = compiled("old.jar", &[("META-INF/mods.toml", b"")]);
        assert_eq!(forge.loaders, ["forge"]);
        assert!(forge.id.is_empty(), "umodm names it after its file");
        assert_eq!(compile(vec![("lib.jar".into(), jar(&[("a.class", b"")]))]), None);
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
        let filler: Vec<u8> = (0..200_000u32).flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes()).collect();
        let bytes = zip::write(&[
            (FABRIC, br#"{"id":"outer","version":"1","jars":[{"file":"i.jar"}]}"#),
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
