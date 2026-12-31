//! The `module` format: the modules of an artifact, each by its
//! `SubModule.xml`, compiled to the Mod JSON umodm reads (SPEC §12 `[[mod]]`).
//!
//! A module goes into the folder of its id, as Vortex has it, whatever the
//! archive calls it: the game looks some of its files up by that name. BLSE is no
//! module, but others ask for what it brings as if it were several.
//! https://github.com/BUTR/Bannerlord.LauncherManager/blob/master/src/Bannerlord.LauncherManager/LauncherManagerHandler.Installer.cs

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::submodule::Module;

/// The bytes of the artifact's file at a path, when `reads` matched it.
pub type Bytes<'a> = dyn Fn(&str) -> Option<&'a [u8]> + 'a;

const SUB_MODULE: &str = "submodule.xml";

const INSTALLER: &str = "fomod/moduleconfig.xml";

/// The names modules ask for BLSE by.
/// https://github.com/BUTR/Bannerlord.BLSE#for-modders
const BLSE: [&str; 2] = ["blse.assemblyresolver", "blse.loadinginterceptor"];

/// Compiles the artifact whose files are `paths`. `None`: it holds neither a
/// module nor BLSE, one module several times, which the user picks from, or an
/// installer, which umodm reads before it asks this format about what that
/// installs (PLUGINS.md §7.1).
pub fn compile(paths: &[&str], bytes: &Bytes<'_>) -> Result<Option<Value>, String> {
    let installer = |path: &&str| {
        let path = path.to_ascii_lowercase();
        path == INSTALLER || path.ends_with(&format!("/{INSTALLER}"))
    };
    if paths.iter().any(installer) {
        return Ok(None);
    }
    let mut roots: Vec<&str> = paths
        .iter()
        .filter(|path| name(path).eq_ignore_ascii_case(SUB_MODULE))
        .map(|path| &path[..path.len() - SUB_MODULE.len()])
        .collect();
    roots.sort_unstable_by_key(|root| (root.matches('/').count(), *root));
    let mut modules: Vec<(&str, Module)> = Vec::new();
    for root in roots {
        // One a module holds is a file of it.
        if modules.iter().any(|(outer, _)| root.starts_with(outer)) {
            continue;
        }
        let own = paths
            .iter()
            .find(|path| path.starts_with(root) && path.len() == root.len() + SUB_MODULE.len());
        let own = own.ok_or_else(|| format!("SubModule.xml is missing from {root}"))?;
        let read = bytes(own).ok_or_else(|| format!("{own} could not be read"))?;
        let read = Module::read(read).map_err(|error| format!("{own}: {error}"))?;
        modules.extend(read.map(|module| (root, module)));
    }
    let ids: BTreeSet<String> = modules.iter().map(|(_, module)| key(&module.id)).collect();
    if modules.is_empty() {
        return Ok(blse(paths));
    }
    if ids.len() < modules.len() || modules.iter().any(|(_, module)| !is_folder(&module.id)) {
        return Ok(None);
    }

    let mut files = Vec::new();
    let mut outside = Vec::new();
    for path in paths {
        match modules.iter().find(|(root, _)| path.starts_with(root)) {
            Some((root, module)) => files.push(json!({
                "file": path,
                "to": format!("game:Modules/{}/{}", module.id, &path[root.len()..]),
            })),
            None if is_doc(path) => {}
            None => outside.push(*path),
        }
    }
    let mut notes = Vec::new();
    if let Some(first) = outside.first() {
        notes.push(match outside.len() - 1 {
            0 => format!("{first} was not installed because it is outside the mod's folder"),
            more => format!(
                "{first} and {more} more were not installed because they are outside the mod's \
                 folder"
            ),
        });
    }

    let mut asks = Asks::default();
    for (_, module) in &modules {
        asks.of(module, &ids);
    }
    let provides = modules.iter().map(|(_, module)| match &module.version {
        Some(version) => format!("{}@{version}", key(&module.id)),
        None => key(&module.id),
    });
    let first = &modules[0].1;
    let mut made = json!({
        "id": first.id,
        "name": if first.name.is_empty() { &first.id } else { &first.name },
        "files": files,
        "provides": provides.collect::<Vec<String>>(),
        "depends": asks.depends,
        // Two copies of one module never load together.
        "conflicts": ids.iter().chain(&asks.conflicts).collect::<Vec<_>>(),
        "load_after": asks.after,
        "load_before": asks.before,
        "titles": asks.titles,
        "notes": notes,
    });
    if let Some(fields) = made.as_object_mut() {
        fields.retain(|_, value| {
            value.as_array().is_none_or(|list| !list.is_empty())
                && value.as_object().is_none_or(|table| !table.is_empty())
        });
    }
    Ok(Some(made))
}

/// What the modules of an artifact ask of others, all together.
#[derive(Default)]
struct Asks {
    depends: Vec<String>,
    conflicts: BTreeSet<String>,
    after: BTreeSet<String>,
    before: BTreeSet<String>,
    titles: BTreeMap<String, String>,
}

impl Asks {
    /// Adds what `module` asks, but of the artifact's `own`.
    fn of(&mut self, module: &Module, own: &BTreeSet<String>) {
        for need in &module.needs {
            let id = key(&need.id);
            if own.contains(&id) {
                continue;
            }
            let title = if BLSE.contains(&id.as_str()) {
                "BLSE"
            } else {
                &need.id
            };
            self.titles.insert(id.clone(), title.to_owned());
            let asked = match &need.version {
                Some(version) => format!("{id}@>={version}"),
                None => id,
            };
            if !self.depends.contains(&asked) {
                self.depends.push(asked);
            }
        }
        for (ids, list) in [
            (&module.conflicts, &mut self.conflicts),
            (&module.after, &mut self.after),
            (&module.before, &mut self.before),
        ] {
            list.extend(ids.iter().map(|id| key(id)).filter(|id| !own.contains(id)));
        }
    }
}

/// BLSE, which lies beside the game's programs.
fn blse(paths: &[&str]) -> Option<Value> {
    let root = paths.iter().find_map(|path| {
        let bin = path.find("bin/")?;
        let is =
            name(path).starts_with("Bannerlord.BLSE.") && (bin == 0 || path[..bin].ends_with('/'));
        is.then_some(&path[..bin])
    })?;
    let files = paths.iter().filter_map(|path| {
        let to = path
            .strip_prefix(root)
            .filter(|to| to.starts_with("bin/"))?;
        Some(json!({ "file": path, "to": format!("game:{to}") }))
    });
    Some(json!({
        "id": "BLSE",
        "name": "Bannerlord Software Extender",
        "files": files.collect::<Vec<Value>>(),
        "provides": BLSE,
        "conflicts": BLSE,
    }))
}

/// The id modules name one by: umodm compares names as they are written.
fn key(id: &str) -> String {
    id.to_lowercase()
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether a module's id is a folder's name too.
fn is_folder(id: &str) -> bool {
    !id.starts_with('.')
        && !id.ends_with(['.', ' '])
        && !id.contains(|c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c))
}

/// Whether a file beside the modules is for the user to read.
fn is_doc(path: &str) -> bool {
    let extension = name(path).rsplit_once('.').map_or("", |(_, last)| last);
    [
        "txt", "md", "pdf", "png", "jpg", "jpeg", "gif", "webp", "url", "html", "rtf", "docx",
    ]
    .iter()
    .any(|doc| extension.eq_ignore_ascii_case(doc))
        || name(path).to_ascii_lowercase().starts_with("license")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(files: &[(&str, &str)]) -> Result<Option<Value>, String> {
        let paths: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
        let bytes = |path: &str| {
            let file = files.iter().find(|(own, _)| *own == path);
            file.map(|(_, text)| text.as_bytes())
        };
        compile(&paths, &bytes)
    }

    #[test]
    fn a_module_goes_into_the_folder_of_its_id() {
        let kit = "<Module><Id value='Kit'/><Name value='The Kit'/><Version value='v1.0.0'/>\
            <DependedModules><DependedModule Id='Bannerlord.Harmony'/>\
            <DependedModule Id='BLSE.AssemblyResolver'/><DependedModule Id='Kit.Extra'/>\
            </DependedModules></Module>";
        let made = run(&[
            ("SubModule.xml", kit),
            ("bin/Win64_Shipping_Client/Kit.dll", ""),
            ("Source/SubModule.xml", "not read"),
        ]);
        let made = made.unwrap().unwrap();
        assert_eq!(
            made["files"][1]["to"],
            "game:Modules/Kit/bin/Win64_Shipping_Client/Kit.dll"
        );
        assert_eq!(made["provides"], json!(["kit@1.0.0"]));
        assert_eq!(
            made["depends"],
            json!(["bannerlord.harmony", "blse.assemblyresolver", "kit.extra"])
        );
        assert_eq!(made["titles"]["blse.assemblyresolver"], "BLSE");
    }

    #[test]
    fn modules_of_one_archive_meet_each_others_needs() {
        let base = "<Module><Id value='Base'/></Module>";
        let more = "<Module><Id value='More'/><DependedModules><DependedModule Id='base'/>\
            </DependedModules></Module>";
        let files = [
            ("Modules/Base/SubModule.xml", base),
            ("Modules/More v2/submodule.xml", more),
            ("Modules/More v2/GUI/a.xml", ""),
            ("Tools/a.exe", ""),
            ("Readme.txt", ""),
        ];
        let made = run(&files).unwrap().unwrap();
        assert_eq!(made["files"][2]["to"], "game:Modules/More/GUI/a.xml");
        assert_eq!(made.get("depends"), None);
        assert_eq!(made["conflicts"], json!(["base", "more"]));
        assert_eq!(made["notes"].as_array().map(Vec::len), Some(1));
        // Two builds of one module are the user's to pick from.
        let twice = [("1.0/A/SubModule.xml", base), ("1.1/A/SubModule.xml", base)];
        assert_eq!(run(&twice), Ok(None));
        let asks = [("A/SubModule.xml", base), ("Fomod/ModuleConfig.xml", "")];
        assert_eq!(run(&asks), Ok(None));
    }

    #[test]
    fn blse_lies_beside_the_programs() {
        let files = [
            (
                "BLSE/bin/Win64_Shipping_Client/Bannerlord.BLSE.Shared.dll",
                "",
            ),
            ("BLSE/readme.txt", ""),
        ];
        let made = run(&files).unwrap().unwrap();
        assert_eq!(
            made["files"],
            json!([{
                "file": "BLSE/bin/Win64_Shipping_Client/Bannerlord.BLSE.Shared.dll",
                "to": "game:bin/Win64_Shipping_Client/Bannerlord.BLSE.Shared.dll",
            }])
        );
        assert_eq!(run(&[("bin/Win64_Shipping_Client/a.dll", "")]), Ok(None));
    }
}
