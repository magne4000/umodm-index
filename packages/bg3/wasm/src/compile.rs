//! The `pak` format: a Baldur's Gate 3 mod, compiled to the Mod JSON umodm
//! reads (SPEC §12 `[[mod]]`).
//!
//! A mod is whatever a BG3 mod archive holds, in the three places the game
//! reads mods from:
//!
//! - `.pak` files, which go in `Mods/` under the user's local app data and
//!   load in `modsettings.lsx`'s order. Each pak's `Mods/<Folder>/meta.lsx`
//!   names its module: the mod provides the module's UUID at its version,
//!   depends on the modules its `Dependencies` list (Larian's own left out)
//!   and on the Script Extender when a pak holds scripts for it, and keeps the module's fields as metadata, which the `modsettings`
//!   writer reads ([`crate::writer`]). A pak without a meta.lsx is an
//!   override pak, placed but never listed.
//! - Loose files under the game's `Data/` folder, as texture replacers ship
//!   them: `Data/...`, or the folders a pak's own file tree starts with,
//!   `Public/`, `Generated/`, `Localization/` and `Mods/` (bg3.wiki,
//!   https://bg3.wiki/wiki/Modding:Folder_Structure; Vortex's BG3 extension
//!   reads `Public/` and `Generated/` as loose data the same way,
//!   https://github.com/Nexus-Mods/vortex-games/blob/cf98b44ab56b958660d4a688fd95beacd726ddff/game-baldursgate3/installers.ts#L218-L258).
//! - Native Mod Loader plugins: DLLs under `bin/NativeMods/`, shipped as
//!   such, as `NativeMods/...`, or as a bare DLL with its config beside it
//!   ("Place NativeCameraTweaks.dll and NativeCameraTweaks.toml inside
//!   Baldurs Gate 3\bin\NativeMods\", https://www.nexusmods.com/baldursgate3/mods/945).
//!
//! Folders around those are the archive's wrapping: the mod's `strip` takes
//! them off. `info.json`, which BG3 Modder's Multitool ships beside the paks
//! (`Models/InfoJson.cs`, `Services/DragAndDropHelper.cs`,
//! https://gitlab.com/ShinyHobo/bg3-modders-multitool/-/tree/a9686d9cfe81346fac89615175906477c5bb9b30),
//! holds each pak's module info too: it stands in for a meta.lsx this format
//! cannot read. Readmes and pictures are left out. Variants an archive
//! offers side by side, files that land on one target or paks of one
//! module, become a choice ([`variants`]).
//!
//! The game file's `bg3/pak` contract places what is left, so [`place`]
//! mirrors its rules: a member they would put anywhere else is left out and
//! named in `notes`.
//!
//! A FOMOD installer says itself where its files go: umodm reads it, and asks
//! this format what the files are ([`has_installer`]).

use std::collections::BTreeMap;

use serde::Serialize;

use crate::bg3pak::{self, Dependency, ModMeta, PakInfo, is_larian_module};

/// The Mod JSON this format returns.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Mod {
    /// The first module's `Name` as a slug; empty for the host to fill.
    pub id: String,
    /// The first module's `Name`; empty for the host to fill.
    pub name: String,
    pub files: Vec<String>,
    /// The folders wrapping what the game reads.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub strip: Vec<String>,
    /// Each module's UUID at its version; the lowest of its variants'.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<String>,
    /// The modules the paks need, each at least at the version their
    /// meta.lsx names, and the Script Extender for scripts; a variant's count
    /// whichever is chosen.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depends: Vec<String>,
    /// Each module's UUID again: the game loads a module once, so another
    /// mod that ships it cannot load beside this one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
    /// What the paks call the modules of `depends`, by UUID.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub titles: BTreeMap<String, String>,
    /// One choice per set of variants.
    #[serde(rename = "choice", skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// One option per variant, which its choice selects.
    #[serde(rename = "option", skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ModOption>,
    /// Pak member -> the module fields modsettings.lsx lists.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, BTreeMap<String, Value>>,
    /// What this format could not honour, one line each.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// A choice between variants (SPEC §5 `[[mod.choice]]`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
    /// The first variant, in path order.
    pub default: String,
    pub values: Vec<ChoiceValue>,
}

/// A variant a choice offers: its option's id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChoiceValue {
    pub id: String,
}

/// One variant: its files, installed while its choice takes its value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModOption {
    pub id: String,
    pub files: Vec<String>,
    pub when: Vec<BTreeMap<String, Vec<String>>>,
}

/// A metadata value (SPEC §4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Value {
    Integer(i64),
    Text(String),
}

/// The metadata fields, as modsettings.lsx names them. `Version64` and
/// `PublishHandle` are 64-bit and kept as decimal text, which no reader
/// rounds; `Order` ranks a mod's own paks when it ships several modules.
pub mod field {
    pub const UUID: &str = "UUID";
    pub const FOLDER: &str = "Folder";
    pub const NAME: &str = "Name";
    pub const VERSION64: &str = "Version64";
    pub const MD5: &str = "MD5";
    pub const PUBLISH_HANDLE: &str = "PublishHandle";
    pub const ORDER: &str = "Order";
}

/// The name a mod with scripts asks for the Script Extender by: one its hook
/// `provides` in the game file.
const SCRIPT_EXTENDER: &str = "bg3se";

/// The loaders' own files, by file name: they are hooks (the game file's
/// `[[hook]]`s, id and name), which umodm installs itself, never a mod's.
const HOOK_FILES: [(&str, &str, &str); 3] = [
    ("DWrite.dll", "bg3se", "BG3 Script Extender"),
    ("bink2w64.dll", "native_mod_loader", "Native Mod Loader"),
    (
        "bink2w64_original.dll",
        "native_mod_loader",
        "Native Mod Loader",
    ),
];

/// The folders a pak's file tree starts with, which `Data/` overrides.
const DATA_FOLDERS: [&str; 4] = ["Public", "Generated", "Localization", "Mods"];

/// The user's folder scripts read their files from, and write their settings to.
const EXTENDER_FOLDER: &str = "Script Extender";

/// A native plugin's config beside its DLL.
const CONFIG_EXTENSIONS: [&str; 3] = ["toml", "ini", "json"];

/// Files a mod ships for its users to read: left out without a note.
const DOC_EXTENSIONS: [&str; 15] = [
    "txt", "md", "pdf", "png", "jpg", "jpeg", "gif", "webp", "bmp", "url", "html", "htm", "rtf",
    "docx", "lnk",
];

/// The bytes of the artifact files `reads` matched, by path.
pub type Bytes<'a> = dyn Fn(&str) -> Option<&'a [u8]> + 'a;

/// `len` bytes at `offset` of an artifact file, fewer only where the file
/// ends: the paks, which a mod may ship by the GB, are read by range.
pub type Range<'a> = dyn Fn(&str, u64, u64) -> Result<Vec<u8>, String> + 'a;

/// Where a member lands: a path under a root, `userdata:Mods/...` or
/// `game:...`.
type Target = String;

/// What a file of the artifact is.
enum Kind {
    /// A file the game reads: the folder wrapping it, which `strip` takes
    /// off (empty for none), and where it lands.
    Placed(String, Target),
    /// A file of the game's `bin/` outside `bin/NativeMods/`.
    Bin,
    /// Anything else.
    Other,
}

/// A file the mod installs.
struct Member {
    path: String,
    /// The folder wrapping it, which `strip` takes off; empty for none.
    wrapper: String,
    target: Target,
}

/// Whether the artifact holds a FOMOD installer, XML or a script. It says
/// where the files go, so umodm reads it, then asks this format about the
/// files it installs (PLUGINS.md §7.1).
pub fn has_installer(paths: &[String]) -> bool {
    paths.iter().any(|path| {
        let mut parts = path.rsplit('/');
        let file = parts.next().unwrap_or_default().to_ascii_lowercase();
        parts
            .next()
            .is_some_and(|folder| folder.eq_ignore_ascii_case("fomod"))
            && (file == "moduleconfig.xml" || file.ends_with(".cs"))
    })
}

/// Compiles the artifact whose files are `paths`; `bytes` gives those its
/// `reads` matched (`info.json`), `range` the bytes of its paks. `None`:
/// nothing in it is a BG3 mod.
pub fn compile(
    paths: &[String],
    bytes: &Bytes<'_>,
    range: &Range<'_>,
) -> Result<Option<Mod>, String> {
    let mut members = Vec::new();
    let mut notes = Vec::new();
    let mut hooks: Vec<(&str, &str)> = Vec::new();
    // What the game reads nowhere, by the folder at the top that holds it.
    let mut others: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut sorted: Vec<&String> = paths.iter().collect();
    sorted.sort();

    let natives: Vec<(String, String)> = sorted
        .iter()
        .filter(|p| extension(p).eq_ignore_ascii_case("dll") && !is_hook_file(p))
        .map(|p| split_stem(p))
        .collect();
    for path in sorted.iter().copied() {
        let parts: Vec<&str> = path.split('/').collect();
        let file = parts[parts.len() - 1];
        if let Some((_, id, name)) = HOOK_FILES
            .iter()
            .find(|(hook_file, ..)| file.eq_ignore_ascii_case(hook_file))
        {
            notes.push(format!(
                "{path} is the {name}'s (hook {id}): left out, umodm installs it with the mods \
                 that need it"
            ));
            hooks.push((id, name));
            continue;
        }
        match classify(&parts, &natives) {
            Kind::Placed(wrapper, target) => members.push(Member {
                path: path.clone(),
                wrapper,
                target,
            }),
            Kind::Bin => notes.push(format!(
                "{path} goes in the game's bin/ outside bin/NativeMods/, where no plane is: \
                 left out"
            )),
            Kind::Other if is_doc(path) => {}
            Kind::Other => others.entry(parts[0]).or_default().push(path),
        }
    }
    notes.extend(others.iter().map(|(top, files)| {
        let what = match files[..] {
            [file] => format!("{file} lies"),
            _ => format!("{top}/ ({} files) lies", files.len()),
        };
        format!("{what} outside Data/, bin/NativeMods/ and the Mods folder: left out")
    }));

    // Leaving a member out can drop a folder from `strip`, which moves the
    // others: check again until nothing changes. Members that land on one
    // target stay: they are variants (below).
    let strip = loop {
        let strip = strip_of(&members);
        let count = members.len();
        members.retain(|m| match place(&m.path, &strip) {
            Some(target) if target.eq_ignore_ascii_case(&m.target) => true,
            landed => {
                notes.push(format!(
                    "{} would land at {}, not {}, once its folder is stripped: left out",
                    m.path,
                    landed.as_deref().unwrap_or("no place"),
                    m.target
                ));
                false
            }
        });
        if members.len() == count {
            break strip;
        }
    };
    if members.is_empty() {
        if let Some((id, name)) = hooks.first() {
            return Err(format!(
                "this is the {name} (hook {id}), not a mod: umodm installs it by itself with the \
                 mods that need it"
            ));
        }
        if !notes.is_empty() {
            return Err(format!("nothing to install: {}", notes.join("; ")));
        }
        return Ok(None);
    }

    let info = info_json(&sorted, bytes)?;
    let paks: Vec<&Member> = members
        .iter()
        .filter(|m| extension(&m.path).eq_ignore_ascii_case("pak"))
        .collect();
    let mut modules: Vec<(String, ModMeta)> = Vec::new();
    let mut scripts = false;
    for pak in &paks {
        if part_of(&pak.path, &paks).is_some() {
            continue;
        }
        let read = read_pak(&pak.path, range);
        scripts |= read.as_ref().is_ok_and(|read| read.scripts);
        match read.and_then(|read| read.meta.map_err(|error| error.to_string())) {
            Ok(Some(meta)) if !is_larian_module(&meta.uuid) => {
                modules.push((pak.path.clone(), meta));
            }
            Ok(_) => notes.push(format!(
                "{} holds no module (no meta.lsx of its own): the game loads it from Mods \
                 without a modsettings.lsx entry, so its load order cannot be set",
                pak.path
            )),
            Err(error) => match from_info(&pak.path, &paks, &info) {
                Some(meta) => {
                    notes.push(format!(
                        "{}'s meta.lsx cannot be read ({error}): its module comes from info.json",
                        pak.path
                    ));
                    modules.push((pak.path.clone(), meta));
                }
                None => return Err(format!("{}: {error}", pak.path)),
            },
        }
    }
    order_modules(&mut modules);
    let (files, choices, options) = variants(&members, &modules);

    let name = modules
        .first()
        .map(|(_, meta)| {
            if meta.name.trim().is_empty() {
                meta.folder.clone()
            } else {
                meta.name.clone()
            }
        })
        .unwrap_or_default();
    let mut compiled = Mod {
        id: slug(&name),
        name,
        files,
        strip,
        choices,
        options,
        notes,
        ..Mod::default()
    };
    relations(&modules, &mut compiled);
    if scripts {
        compiled.depends.push(SCRIPT_EXTENDER.to_owned());
    }
    // Variants of one module are one module: Order ranks distinct ones.
    let ranked = compiled.provides.len() > 1;
    for (index, (path, meta)) in modules.iter().enumerate() {
        let order = ranked.then_some(index);
        compiled.metadata.insert(path.clone(), fields(meta, order));
    }
    Ok(Some(compiled))
}

/// What the file at `parts` is. The first folder that says where it goes
/// decides; the folders before it wrap it.
fn classify(parts: &[&str], natives: &[(String, String)]) -> Kind {
    let last = parts.len() - 1;
    let file = parts[last];
    if extension(file).eq_ignore_ascii_case("pak") {
        return Kind::Placed(parts[..last].join("/"), format!("userdata:Mods/{file}"));
    }
    for (i, part) in parts[..last].iter().enumerate() {
        let wrapper = parts[..i].join("/");
        let rest = |from: usize| parts[from..].join("/");
        if part.eq_ignore_ascii_case("bin") {
            return if i + 1 < last && parts[i + 1].eq_ignore_ascii_case("NativeMods") {
                Kind::Placed(wrapper, format!("game:bin/NativeMods/{}", rest(i + 2)))
            } else {
                Kind::Bin
            };
        }
        if part.eq_ignore_ascii_case(EXTENDER_FOLDER) {
            return Kind::Placed(
                wrapper,
                format!("userdata:{EXTENDER_FOLDER}/{}", rest(i + 1)),
            );
        }
        if part.eq_ignore_ascii_case("NativeMods") {
            return Kind::Placed(wrapper, format!("game:bin/NativeMods/{}", rest(i + 1)));
        }
        if part.eq_ignore_ascii_case("Data") {
            return Kind::Placed(wrapper, format!("game:Data/{}", rest(i + 1)));
        }
        if DATA_FOLDERS.iter().any(|f| part.eq_ignore_ascii_case(f)) {
            return Kind::Placed(wrapper, format!("game:Data/{}", rest(i)));
        }
    }
    let (dir, stem) = split_stem(&parts.join("/"));
    let ext = extension(file);
    let native = ext.eq_ignore_ascii_case("dll")
        || CONFIG_EXTENSIONS
            .iter()
            .any(|c| ext.eq_ignore_ascii_case(c))
            && natives
                .iter()
                .any(|(d, s)| d.eq_ignore_ascii_case(&dir) && s.eq_ignore_ascii_case(&stem));
    if native {
        Kind::Placed(dir, format!("game:bin/NativeMods/{file}"))
    } else {
        Kind::Other
    }
}

/// The game file's `bg3/pak` contract: where `path` lands once the longest
/// folder of `strip` holding it is taken off. Its rules, in order:
/// `*.pak` at `userdata:Mods`; `Data/**`, `bin/NativeMods/**` at the game's
/// root; `NativeMods/**` at `game:bin`; `Public/**`, `Generated/**`,
/// `Localization/**`, `Mods/**` at `game:Data`; `Script Extender/**` at
/// `userdata:`; `*` at `game:bin/NativeMods`.
pub fn place(path: &str, strip: &[String]) -> Option<Target> {
    let rest = strip
        .iter()
        .filter_map(|folder| {
            let prefix = path.get(..folder.len() + 1)?;
            // Checked first: a `/` there makes `folder.len()` a char boundary.
            (prefix.ends_with('/') && prefix[..folder.len()].eq_ignore_ascii_case(folder))
                .then(|| &path[folder.len() + 1..])
        })
        .min_by_key(|rest| rest.len())
        .unwrap_or(path);
    let parts: Vec<&str> = rest.split('/').collect();
    let top = |name: &str| parts.len() > 1 && parts[0].eq_ignore_ascii_case(name);
    if parts.len() == 1 && extension(rest).eq_ignore_ascii_case("pak") {
        Some(format!("userdata:Mods/{rest}"))
    } else if top("Data")
        || top("bin") && parts.len() > 2 && parts[1].eq_ignore_ascii_case("NativeMods")
    {
        Some(format!("game:{rest}"))
    } else if top("NativeMods") {
        Some(format!("game:bin/{rest}"))
    } else if DATA_FOLDERS.iter().any(|f| top(f)) {
        Some(format!("game:Data/{rest}"))
    } else if top(EXTENDER_FOLDER) {
        Some(format!(
            "userdata:{EXTENDER_FOLDER}/{}",
            parts[1..].join("/")
        ))
    } else if parts.len() == 1 {
        Some(format!("game:bin/NativeMods/{rest}"))
    } else {
        None
    }
}

/// The folders wrapping the members, each once, in path order.
fn strip_of(members: &[Member]) -> Vec<String> {
    let mut strip: Vec<String> = Vec::new();
    for m in members {
        if !m.wrapper.is_empty() && !strip.iter().any(|s| s.eq_ignore_ascii_case(&m.wrapper)) {
            strip.push(m.wrapper.clone());
        }
    }
    strip.sort();
    strip
}

/// Splits the members into the files every profile installs and variants.
///
/// Two members are rivals when they land on one target, or hold one module
/// (the game loads a module once): an archive offering versions of a mod
/// side by side, as "pick one" folders. Each rival's variant is its folder
/// (every member it wraps) when no rival shares that folder, else the
/// member alone. Variants that rival each other form one choice, whose
/// values are their options, the first in path order the default.
fn variants(
    members: &[Member],
    modules: &[(String, ModMeta)],
) -> (Vec<String>, Vec<Choice>, Vec<ModOption>) {
    let uuid = |m: &Member| {
        modules
            .iter()
            .find(|(path, _)| *path == m.path)
            .map(|(_, meta)| meta.uuid.trim())
    };
    let rivals = |a: &Member, b: &Member| {
        a.target.eq_ignore_ascii_case(&b.target)
            || matches!((uuid(a), uuid(b)), (Some(x), Some(y)) if x.eq_ignore_ascii_case(y))
    };
    let pairs: Vec<(usize, usize)> = (0..members.len())
        .flat_map(|i| (i + 1..members.len()).map(move |j| (i, j)))
        .filter(|&(i, j)| rivals(&members[i], &members[j]))
        .collect();
    if pairs.is_empty() {
        return (
            members.iter().map(|m| m.path.clone()).collect(),
            Vec::new(),
            Vec::new(),
        );
    }

    // A rival's variant: its folder, unless a rival of it shares the folder.
    let alone: Vec<bool> = (0..members.len())
        .map(|i| {
            members[i].wrapper.is_empty()
                || pairs.iter().any(|&(a, b)| {
                    (a == i || b == i)
                        && members[a].wrapper.eq_ignore_ascii_case(&members[b].wrapper)
                })
        })
        .collect();
    let in_pair = |i: usize| pairs.iter().any(|&(a, b)| a == i || b == i);
    let key = |i: usize| -> Option<String> {
        if in_pair(i) {
            Some(if alone[i] {
                members[i].path.clone()
            } else {
                members[i].wrapper.clone()
            })
        } else {
            None
        }
    };
    // Every rival's variant, then the members each variant holds.
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for i in 0..members.len() {
        if let Some(k) = key(i)
            && !groups.iter().any(|(g, _)| g.eq_ignore_ascii_case(&k))
        {
            groups.push((k, Vec::new()));
        }
    }
    let mut files = Vec::new();
    for (i, m) in members.iter().enumerate() {
        let own = key(i).or_else(|| {
            // A member that rivals nothing goes with its folder's variant.
            groups
                .iter()
                .find(|(g, _)| m.wrapper.eq_ignore_ascii_case(g))
                .map(|(g, _)| g.clone())
                .filter(|_| !m.wrapper.is_empty())
        });
        match own.and_then(|k| groups.iter_mut().find(|(g, _)| g.eq_ignore_ascii_case(&k))) {
            Some((_, held)) => held.push(i),
            None => files.push(m.path.clone()),
        }
    }

    // Variants that rival each other, joined: each set is one choice.
    let group_of = |i: usize| {
        groups
            .iter()
            .position(|(_, held)| held.contains(&i))
            .expect("every rival is in a variant")
    };
    let mut set: Vec<usize> = (0..groups.len()).collect();
    fn root(set: &mut [usize], mut g: usize) -> usize {
        while set[g] != g {
            g = set[g];
        }
        g
    }
    for &(a, b) in &pairs {
        let (ra, rb) = (root(&mut set, group_of(a)), root(&mut set, group_of(b)));
        set[ra.max(rb)] = ra.min(rb);
    }
    let mut choices: Vec<Choice> = Vec::new();
    let mut options = Vec::new();
    for g in 0..groups.len() {
        let r = root(&mut set, g);
        let mut values: Vec<&str> = (0..groups.len())
            .filter(|&o| root(&mut set, o) == r)
            .map(|o| groups[o].0.as_str())
            .collect();
        values.sort();
        if r != g {
            continue;
        }
        let id = match choices.len() {
            0 => "variant".to_owned(),
            n => format!("variant-{}", n + 1),
        };
        let first = pairs
            .iter()
            .find(|&&(a, _)| root(&mut set, group_of(a)) == r)
            .map(|&(a, _)| &members[a].target)
            .expect("a set has a rival pair");
        let target = first.rsplit('/').next().unwrap_or(first);
        for value in &values {
            let (_, held) = &groups[groups.iter().position(|(k, _)| k == value).unwrap_or(0)];
            options.push(ModOption {
                id: (*value).to_owned(),
                files: held.iter().map(|&i| members[i].path.clone()).collect(),
                when: vec![BTreeMap::from([(id.clone(), vec![(*value).to_owned()])])],
            });
        }
        choices.push(Choice {
            name: format!("Which {target}"),
            default: values[0].to_owned(),
            values: values
                .iter()
                .map(|v| ChoiceValue {
                    id: (*v).to_owned(),
                })
                .collect(),
            id,
        });
    }
    (files, choices, options)
}

/// Puts a module the mod's other paks depend on before them, keeping path
/// order otherwise: the order the writer lists them in.
fn order_modules(modules: &mut Vec<(String, ModMeta)>) {
    let mut rest = std::mem::take(modules);
    while !rest.is_empty() {
        let ready = rest
            .iter()
            .position(|(_, m)| {
                !m.dependencies.iter().any(|d| {
                    rest.iter()
                        .any(|(_, o)| !std::ptr::eq(o, m) && same_uuid(&o.uuid, &d.uuid))
                })
            })
            // A cycle: keep path order.
            .unwrap_or(0);
        modules.push(rest.remove(ready));
    }
}

/// `provides`, `depends` and `conflicts` from the modules.
fn relations(modules: &[(String, ModMeta)], compiled: &mut Mod) {
    // Variants of one module provide its lowest version: the one any choice
    // satisfies.
    let mut provided: Vec<(String, i64)> = Vec::new();
    for (_, meta) in modules {
        let uuid = meta.uuid.trim().to_ascii_lowercase();
        let at = meta.version64.unwrap_or(0);
        match provided.iter_mut().find(|(u, _)| *u == uuid) {
            Some((_, v)) => *v = (*v).min(at),
            None => provided.push((uuid, at)),
        }
    }
    for (uuid, at) in provided {
        compiled.provides.push(format!("{uuid}@{}", version(at)));
        compiled.conflicts.push(uuid);
    }
    let mut needs: Vec<(String, i64)> = Vec::new();
    for dep in modules.iter().flat_map(|(_, m)| &m.dependencies) {
        let uuid = dep.uuid.trim().to_ascii_lowercase();
        if is_larian_module(&uuid) || modules.iter().any(|(_, m)| same_uuid(&m.uuid, &uuid)) {
            continue;
        }
        if let Some(name) = [&dep.name, &dep.folder]
            .into_iter()
            .flatten()
            .find(|name| !name.trim().is_empty())
        {
            let titles = &mut compiled.titles;
            titles
                .entry(uuid.clone())
                .or_insert_with(|| name.trim().to_owned());
        }
        let at_least = dep.version64.unwrap_or(0).max(0);
        match needs.iter_mut().find(|(u, _)| *u == uuid) {
            Some((_, v)) => *v = (*v).max(at_least),
            None => needs.push((uuid, at_least)),
        }
    }
    compiled.depends = needs
        .into_iter()
        .map(|(uuid, v)| {
            if v == 0 {
                uuid
            } else {
                format!("{uuid}@>={}", version(v))
            }
        })
        .collect();
}

/// The metadata of one module.
fn fields(meta: &ModMeta, order: Option<usize>) -> BTreeMap<String, Value> {
    let mut fields = BTreeMap::new();
    let mut text = |key: &str, value: String| {
        fields.insert(key.to_owned(), Value::Text(value));
    };
    text(field::UUID, meta.uuid.trim().to_owned());
    text(field::FOLDER, meta.folder.clone());
    text(field::NAME, meta.name.clone());
    if let Some(v) = meta.version64 {
        text(field::VERSION64, v.to_string());
    }
    if let Some(md5) = meta.md5.as_ref().filter(|m| !m.trim().is_empty()) {
        text(field::MD5, md5.clone());
    }
    if let Some(handle) = meta.publish_handle {
        text(field::PUBLISH_HANDLE, handle.to_string());
    }
    if let Some(order) = order {
        fields.insert(field::ORDER.to_owned(), Value::Integer(order as i64));
    }
    fields
}

/// A `Version64` as `major.minor.revision.build`, LSLib's packing: major:7
/// @55, minor:8 @47, revision:16 @31, build:31 (`LSLib/LS/Resource.cs`
/// `PackedVersion`, wasm/NOTES.md).
pub fn version(v64: i64) -> String {
    let v = v64 as u64;
    format!(
        "{}.{}.{}.{}",
        v >> 55,
        (v >> 47) & 0xff,
        (v >> 31) & 0xffff,
        v & 0x7fff_ffff
    )
}

/// The module of the pak at `path`, its other parts (`<name>_<n>.pak`)
/// read from beside it: three ranges, its header, its file list and its
/// meta.lsx.
pub fn read_pak(path: &str, range: &Range<'_>) -> Result<PakInfo, String> {
    let (dir, stem) = split_stem(path);
    let file = path.rsplit('/').next().unwrap_or(path);
    bg3pak::read_info_from(Some(file), |part, offset, len| {
        if part == 0 {
            return range(path, offset, len);
        }
        let name = format!("{stem}_{part}.pak");
        let other = if dir.is_empty() {
            name
        } else {
            format!("{dir}/{name}")
        };
        range(&other, offset, len)
    })
    .map_err(|error| error.to_string())
}

/// The artifact's paks that may hold a module: every pak but the later
/// parts of another (`<name>_<n>.pak`).
pub fn module_paks(paths: &[String]) -> impl Iterator<Item = &String> {
    let paks: Vec<(String, String)> = paths
        .iter()
        .filter(|p| extension(p).eq_ignore_ascii_case("pak"))
        .map(|p| split_stem(p))
        .collect();
    paths.iter().filter(move |path| {
        if !extension(path).eq_ignore_ascii_case("pak") {
            return false;
        }
        let (dir, stem) = split_stem(path);
        !stem.rsplit_once('_').is_some_and(|(base, number)| {
            !number.is_empty()
                && number.bytes().all(|b| b.is_ascii_digit())
                && paks
                    .iter()
                    .any(|(d, s)| d.eq_ignore_ascii_case(&dir) && s.eq_ignore_ascii_case(base))
        })
    })
}

/// A [`Range`] over files held whole, by path: the tests' and the
/// generator's.
#[cfg(test)]
pub fn whole_range<'a>(
    files: &'a [(String, Vec<u8>)],
) -> impl Fn(&str, u64, u64) -> Result<Vec<u8>, String> + 'a {
    move |path, offset, len| {
        let data = files
            .iter()
            .find(|(p, _)| p.eq_ignore_ascii_case(path))
            .map(|(_, b)| b.as_slice())
            .ok_or_else(|| format!("{path} is missing"))?;
        let start = data
            .len()
            .min(usize::try_from(offset).unwrap_or(usize::MAX));
        let end = data
            .len()
            .min(start.saturating_add(usize::try_from(len).unwrap_or(usize::MAX)));
        Ok(data[start..end].to_vec())
    }
}

/// The pak `path` is a later part of (`<name>_<n>.pak` beside `<name>.pak`,
/// LSLib's `Package.MakePartFilename`, wasm/NOTES.md), if any.
fn part_of<'a>(path: &str, paks: &[&'a Member]) -> Option<&'a Member> {
    let (dir, stem) = split_stem(path);
    let (base, number) = stem.rsplit_once('_')?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    paks.iter().copied().find(|p| {
        let (d, s) = split_stem(&p.path);
        d.eq_ignore_ascii_case(&dir) && s.eq_ignore_ascii_case(base)
    })
}

/// `info.json`'s modules: the shallowest one the artifact has. Its layout
/// is the Multitool's `InfoJson`: `{"Mods": [{"Name", "Folder", "UUID",
/// "Version", "Dependencies": [{"Name", "Folder", "UUID", "Version"}]}],
/// "MD5"}`, `Version` the meta.lsx's `Version` or `Version64` as text.
fn info_json(paths: &[&String], bytes: &Bytes<'_>) -> Result<Vec<ModMeta>, String> {
    let Some(path) = paths
        .iter()
        .filter(|p| {
            p.rsplit('/')
                .next()
                .is_some_and(|f| f.eq_ignore_ascii_case("info.json"))
        })
        .min_by_key(|p| p.matches('/').count())
    else {
        return Ok(Vec::new());
    };
    let Some(raw) = bytes(path) else {
        return Err(format!("{path} is listed but its bytes were not given"));
    };
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    // A malformed info.json only loses its fallback.
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(raw) else {
        return Ok(Vec::new());
    };
    let text = |v: &serde_json::Value, key: &str| -> Option<String> {
        match v.get(key)? {
            serde_json::Value::String(s) => Some(s.trim().to_owned()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    };
    // BG3ModManager reads a lone version as Version64 too (wasm/NOTES.md).
    let version64 = |v: &serde_json::Value| text(v, "Version").and_then(|s| s.parse::<i64>().ok());
    let mods = json.get("Mods").and_then(|m| m.as_array());
    Ok(mods
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let uuid = text(m, "UUID").filter(|u| !u.is_empty())?;
            let dependencies = m
                .get("Dependencies")
                .and_then(|d| d.as_array())
                .into_iter()
                .flatten()
                .filter_map(|d| {
                    Some(Dependency {
                        uuid: text(d, "UUID").filter(|u| !u.is_empty())?,
                        folder: text(d, "Folder"),
                        name: text(d, "Name"),
                        version64: version64(d),
                    })
                })
                .collect();
            Some(ModMeta {
                folder: text(m, "Folder").unwrap_or_default(),
                name: text(m, "Name").unwrap_or_default(),
                version64: version64(m),
                publish_handle: None,
                md5: None,
                dependencies,
                uuid,
            })
        })
        .collect())
}

/// The info.json module of the pak at `path`: the one whose `Folder` is the
/// pak's name, else the only one when the mod has one pak.
fn from_info(path: &str, paks: &[&Member], info: &[ModMeta]) -> Option<ModMeta> {
    let (_, stem) = split_stem(path);
    info.iter()
        .find(|m| m.folder.eq_ignore_ascii_case(&stem))
        .or_else(|| (paks.len() == 1 && info.len() == 1).then(|| &info[0]))
        .cloned()
}

fn same_uuid(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn is_hook_file(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    HOOK_FILES
        .iter()
        .any(|(hook_file, ..)| file.eq_ignore_ascii_case(hook_file))
}

fn is_doc(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    let ext = extension(file);
    file.eq_ignore_ascii_case("info.json")
        || file.to_ascii_lowercase().starts_with("readme")
        || DOC_EXTENSIONS.iter().any(|d| ext.eq_ignore_ascii_case(d))
}

/// The extension of a path's file name, without its dot; empty for none.
fn extension(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or("", |(_, ext)| ext)
}

/// A path's folder and its file name's stem.
fn split_stem(path: &str) -> (String, String) {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    (dir.to_owned(), stem.to_owned())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bg3pak::Compression;
    use crate::bg3pak::testpak::{TestFile, build};
    use crate::fixture::{GUSTAVX_UUID, meta_lsx, pak, v64};

    const A: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const B: &str = "bbbbbbbb-0000-4000-8000-000000000002";

    /// Compiles an artifact of `files`, path and bytes.
    fn run(files: &[(&str, Vec<u8>)]) -> Result<Option<Mod>, String> {
        let paths: Vec<String> = files.iter().map(|(p, _)| (*p).to_owned()).collect();
        let bytes = |path: &str| {
            files
                .iter()
                .find(|(p, _)| *p == path)
                .map(|(_, b)| b.as_slice())
        };
        let owned: Vec<(String, Vec<u8>)> = files
            .iter()
            .map(|(p, b)| ((*p).to_owned(), b.clone()))
            .collect();
        compile(&paths, &bytes, &whole_range(&owned))
    }

    fn compiled(files: &[(&str, Vec<u8>)]) -> Mod {
        run(files).expect("compiles").expect("a mod")
    }

    fn module_pak(uuid: &str, folder: &str, version64: i64, deps: &[(&str, &str, i64)]) -> Vec<u8> {
        let meta = meta_lsx(uuid, folder, folder, version64, deps);
        pak(&[(&format!("Mods/{folder}/meta.lsx"), meta.as_bytes())])
    }

    fn targets(m: &Mod) -> Vec<String> {
        m.files
            .iter()
            .map(|f| place(f, &m.strip).expect("places"))
            .collect()
    }

    #[test]
    fn loose_data_loses_its_wrapper() {
        let m = compiled(&[
            ("Torches/Data/Generated/Public/Shared/Torch.dds", vec![]),
            ("Torches/Readme.txt", vec![]),
            ("Torches/screenshot.png", vec![]),
        ]);
        assert_eq!(m.files, ["Torches/Data/Generated/Public/Shared/Torch.dds"]);
        assert_eq!(m.strip, ["Torches"]);
        assert_eq!(targets(&m), ["game:Data/Generated/Public/Shared/Torch.dds"]);
        assert!(m.id.is_empty() && m.name.is_empty() && m.notes.is_empty());
        assert!(m.provides.is_empty() && m.metadata.is_empty());
    }

    #[test]
    fn a_pak_tree_unpacked_lands_in_data() {
        let m = compiled(&[
            ("Mods/Loose/meta.lsx", vec![]),
            ("Public/Loose/Stats/Generated/Data/Spell.txt", vec![]),
            ("Localization/English/Loose.loca", vec![]),
        ]);
        assert!(m.strip.is_empty());
        assert_eq!(
            targets(&m),
            [
                "game:Data/Localization/English/Loose.loca",
                "game:Data/Mods/Loose/meta.lsx",
                "game:Data/Public/Loose/Stats/Generated/Data/Spell.txt",
            ]
        );
    }

    #[test]
    fn native_plugins_land_in_native_mods() {
        let bare = compiled(&[
            ("NativeCamera.dll", vec![]),
            ("NativeCamera.toml", vec![]),
            ("Other.toml", vec![]),
        ]);
        assert_eq!(bare.files, ["NativeCamera.dll", "NativeCamera.toml"]);
        assert_eq!(
            targets(&bare),
            [
                "game:bin/NativeMods/NativeCamera.dll",
                "game:bin/NativeMods/NativeCamera.toml"
            ]
        );
        assert_eq!(bare.notes.len(), 1, "{:?}", bare.notes);
        assert!(bare.notes[0].starts_with("Other.toml lies outside"));

        let shipped = compiled(&[
            ("WASD/bin/NativeMods/WASD.dll", vec![]),
            ("Extra/NativeMods/Extra.ini", vec![]),
        ]);
        assert_eq!(shipped.strip, ["Extra", "WASD"]);
        assert_eq!(
            targets(&shipped),
            [
                "game:bin/NativeMods/Extra.ini",
                "game:bin/NativeMods/WASD.dll"
            ]
        );
    }

    #[test]
    fn what_scripts_read_lands_in_the_user_s_folder() {
        let shipped = compiled(&[
            ("appdata/Script Extender/Talk/words.lua", vec![]),
            ("Script Extender/Talk/config.json", vec![]),
            ("Extras/one.lua", vec![]),
            ("Extras/two.lua", vec![]),
        ]);
        assert_eq!(
            targets(&shipped),
            [
                "userdata:Script Extender/Talk/config.json",
                "userdata:Script Extender/Talk/words.lua"
            ]
        );
        assert_eq!(shipped.notes.len(), 1, "{:?}", shipped.notes);
        assert!(shipped.notes[0].starts_with("Extras/ (2 files) lies outside"));
    }

    #[test]
    fn the_loaders_are_hooks_not_mods() {
        let se = run(&[("DWrite.dll", vec![])]).expect_err("a hook");
        assert!(se.contains("hook bg3se"), "{se}");
        let nml = run(&[
            ("bin/bink2w64.dll", vec![]),
            ("bin/bink2w64_original.dll", vec![]),
        ])
        .expect_err("a hook");
        assert!(nml.contains("hook native_mod_loader"), "{nml}");

        let bundled = compiled(&[
            ("bin/NativeMods/Camera.dll", vec![]),
            ("bin/bink2w64.dll", vec![]),
            ("bin/dxgi.dll", vec![]),
        ]);
        assert_eq!(bundled.files, ["bin/NativeMods/Camera.dll"]);
        assert_eq!(bundled.notes.len(), 2, "{:?}", bundled.notes);
        assert!(
            bundled
                .notes
                .iter()
                .any(|n| n.contains("hook native_mod_loader"))
        );
        assert!(
            bundled
                .notes
                .iter()
                .any(|n| n.starts_with("bin/dxgi.dll goes in"))
        );
    }

    #[test]
    fn nothing_to_place_is_not_this_format() {
        assert_eq!(run(&[("readme.md", vec![])]), Ok(None));
        assert_eq!(run(&[]), Ok(None));
        let error = run(&[("bin/dxgi.dll", vec![])]).expect_err("nothing the game reads");
        assert!(
            error.starts_with("nothing to install: bin/dxgi.dll goes in"),
            "{error}"
        );
    }

    fn option(m: &Mod, id: &str) -> (Vec<String>, String) {
        let o = m.options.iter().find(|o| o.id == id).expect("the option");
        let (choice, values) = o.when[0].iter().next().expect("a term");
        (o.files.clone(), format!("{choice}={}", values.join(",")))
    }

    #[test]
    fn variant_folders_are_a_choice() {
        let m = compiled(&[
            ("Light/Mod.pak", module_pak(A, "Mod", v64(1, 1, 0, 0), &[])),
            ("Light/Data/Public/Mod/glow.dds", vec![]),
            ("Dark/Mod.pak", module_pak(A, "Mod", v64(1, 0, 0, 0), &[])),
            ("Core.pak", module_pak(B, "Core", 0, &[])),
        ]);
        assert_eq!(m.files, ["Core.pak"]);
        assert_eq!(m.strip, ["Dark", "Light"]);
        assert_eq!(m.choices.len(), 1);
        let choice = &m.choices[0];
        assert_eq!(
            (choice.id.as_str(), choice.name.as_str()),
            ("variant", "Which Mod.pak")
        );
        assert_eq!(choice.default, "Dark");
        assert_eq!(
            choice
                .values
                .iter()
                .map(|v| v.id.as_str())
                .collect::<Vec<_>>(),
            ["Dark", "Light"]
        );
        assert_eq!(
            option(&m, "Dark"),
            (vec!["Dark/Mod.pak".into()], "variant=Dark".into())
        );
        assert_eq!(
            option(&m, "Light"),
            (
                vec![
                    "Light/Data/Public/Mod/glow.dds".into(),
                    "Light/Mod.pak".into()
                ],
                "variant=Light".into()
            )
        );
        // One module, at the version every variant has; each variant's
        // metadata for the writer to pick from.
        assert_eq!(m.provides, [format!("{B}@0.0.0.0"), format!("{A}@1.0.0.0")]);
        assert_eq!(m.conflicts, [B, A]);
        assert!(
            m.metadata.contains_key("Dark/Mod.pak") && m.metadata.contains_key("Light/Mod.pak")
        );
        assert!(m.notes.is_empty(), "{:?}", m.notes);
    }

    #[test]
    fn one_module_in_two_paks_of_a_folder_is_a_choice_of_paks() {
        let m = compiled(&[
            ("ModA.pak", module_pak(A, "Mod", 0, &[])),
            ("ModB.pak", module_pak(A, "Mod", 0, &[])),
            ("Other/X.pak", module_pak(B, "X", 0, &[])),
            ("Other/Y.pak", module_pak(B, "Y", 0, &[])),
        ]);
        assert!(m.files.is_empty(), "{:?}", m.files);
        let ids: Vec<(&str, &str)> = m
            .choices
            .iter()
            .map(|c| (c.id.as_str(), c.default.as_str()))
            .collect();
        assert_eq!(ids, [("variant", "ModA.pak"), ("variant-2", "Other/X.pak")]);
        assert_eq!(option(&m, "Other/Y.pak").1, "variant-2=Other/Y.pak");
        assert_eq!(m.options.len(), 4);
    }

    #[test]
    fn a_strip_that_moves_a_member_leaves_it_out() {
        let m = compiled(&[
            ("Data/Mod.pak", module_pak(A, "Mod", 0, &[])),
            ("Data/Public/Mod/a.txt", vec![]),
            ("Data/b.txt", vec![]),
        ]);
        assert_eq!(m.files, ["Data/Mod.pak", "Data/Public/Mod/a.txt"]);
        assert_eq!(
            targets(&m),
            ["userdata:Mods/Mod.pak", "game:Data/Public/Mod/a.txt"]
        );
        assert!(m.notes[0].starts_with("Data/b.txt would land at game:bin/NativeMods/b.txt"));
    }

    #[test]
    fn a_mods_own_modules_load_dependencies_first() {
        let m = compiled(&[
            (
                "Addon.pak",
                module_pak(
                    A,
                    "Addon",
                    v64(2, 0, 0, 0),
                    &[(B, "Core", v64(1, 0, 0, 0)), (B, "Core", 0)],
                ),
            ),
            (
                "Core.pak",
                module_pak(
                    B,
                    "Core",
                    v64(1, 1, 0, 0),
                    &[
                        (GUSTAVX_UUID, "GustavX", 0),
                        (
                            "CCCCCCCC-0000-4000-8000-000000000003",
                            "Other",
                            v64(0, 3, 0, 0),
                        ),
                    ],
                ),
            ),
        ]);
        assert_eq!(m.name, "Core");
        assert_eq!(m.id, "core");
        assert_eq!(m.provides, [format!("{B}@1.1.0.0"), format!("{A}@2.0.0.0")]);
        assert_eq!(m.conflicts, [B, A]);
        assert_eq!(
            m.depends,
            ["cccccccc-0000-4000-8000-000000000003@>=0.3.0.0"]
        );
        assert_eq!(m.metadata["Core.pak"]["Order"], Value::Integer(0));
        assert_eq!(m.metadata["Addon.pak"]["Order"], Value::Integer(1));
    }

    #[test]
    fn a_dependency_without_a_version_takes_any() {
        let m = compiled(&[("Mod.pak", module_pak(A, "Mod", 0, &[(B, "Core", 0)]))]);
        assert_eq!(m.depends, [B]);
        assert!(!m.metadata["Mod.pak"].contains_key("Order"));
    }

    #[test]
    fn a_larian_meta_is_an_override() {
        let m = compiled(&[(
            "Fixer.pak",
            module_pak("28ac9ce2-2aba-8cda-b3b5-6e922f71b6b8", "GustavDev", 0, &[]),
        )]);
        assert!(m.provides.is_empty() && m.metadata.is_empty());
        assert!(m.notes[0].starts_with("Fixer.pak holds no module"));
    }

    #[test]
    fn reads_a_meta_in_a_later_part() {
        let meta = meta_lsx(A, "Big", "Big", 0, &[]);
        let mut file = TestFile::new("Mods/Big/meta.lsx", meta.as_bytes(), Compression::Lz4);
        // The tests' writer keeps the bytes in the pak; the part holds the
        // same bytes at the same offsets.
        file.part = 1;
        let big = build(18, &[file], false);
        let m = compiled(&[("Big.pak", big.clone()), ("Big_1.pak", big.clone())]);
        assert_eq!(m.files, ["Big.pak", "Big_1.pak"]);
        assert_eq!(m.metadata.keys().collect::<Vec<_>>(), ["Big.pak"]);
        let missing = run(&[("Big.pak", big)]).expect_err("no part 1");
        assert!(missing.contains("Big_1.pak is missing"), "{missing}");
    }

    #[test]
    fn info_json_stands_in_for_an_unreadable_meta() {
        let meta = meta_lsx(A, "Odd", "Odd", 0, &[]);
        let mut file = TestFile::new("Mods/Odd/meta.lsx", meta.as_bytes(), Compression::None);
        // Compression method 5: none LSLib knows.
        file.flags_override = Some(0x05);
        let odd = build(18, &[file], false);
        let info = format!(
            r#"{{"Mods":[{{"Name":"Odd Mod","Folder":"Odd","UUID":"{A}","Version":"{}","Dependencies":[{{"UUID":"{B}","Folder":"Core","Version":"36028797018963968"}}]}}],"MD5":""}}"#,
            v64(1, 0, 0, 0)
        );
        let m = compiled(&[("Odd.pak", odd.clone()), ("info.json", info.into_bytes())]);
        assert_eq!(m.name, "Odd Mod");
        assert_eq!(m.provides, [format!("{A}@1.0.0.0")]);
        assert_eq!(m.depends, [format!("{B}@>=1.0.0.0")]);
        assert_eq!(
            m.titles,
            BTreeMap::from([(B.to_owned(), "Core".to_owned())])
        );
        assert!(
            m.notes[0].starts_with("Odd.pak's meta.lsx cannot be read"),
            "{:?}",
            m.notes
        );
        assert_eq!(m.files, ["Odd.pak"]);

        let error = run(&[("Odd.pak", odd)]).expect_err("no fallback");
        assert!(error.starts_with("Odd.pak: "), "{error}");
        assert!(run(&[("Junk.pak", b"PK\x03\x04".to_vec())]).is_err());
    }
}
