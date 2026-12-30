//! The `moddesc` format: a Mass Effect mod, compiled to the Mod JSON umodm
//! reads (SPEC §12 `[[mod]]`).
//!
//! `moddesc.ini` says what ME3Tweaks Mod Manager installs: DLC folders
//! (`[CUSTOMDLC]`), files of the game itself (`[BASEGAME]`), and alternates,
//! which add, replace or leave out files when the player picks them or while
//! another DLC is there. A pick becomes a choice, and a DLC a fact, so the
//! plan decides again whenever the profile changes. An archive with no
//! `moddesc.ini` is its DLC folders, each for the game its mount file is for.
//!
//! What only Mod Manager can do is named in `notes`: above all merge mods
//! (`.m3m`), which change objects inside the game's own packages.
//!
//! The format's own documentation says what each descriptor means:
//! https://github.com/ME3Tweaks/ME3TweaksModManager/tree/staticfiles/documentation

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::ini::{Ini, Struct, list, structs};
use crate::mount::{self, Game, is_mount};
use crate::terms::{self, Terms, always, and, is, never, not, or};

/// The Mod JSON this format returns.
#[derive(Debug, Default, Serialize)]
pub struct Mod {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<Placed>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depends: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, BTreeMap<String, i64>>,
    #[serde(rename = "choice", skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    #[serde(rename = "fact", skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<Fact>,
    #[serde(rename = "need", skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<Need>,
    #[serde(rename = "option", skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ModOption>,
}

/// A file of the artifact and the game path it lands at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Placed {
    pub file: String,
    pub to: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    pub values: Vec<Value>,
}

#[derive(Debug, Default, Serialize)]
pub struct Value {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<Terms>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_when: Option<Terms>,
}

/// Whether a DLC's mount file is there.
#[derive(Debug, Serialize)]
pub struct Fact {
    pub id: String,
    pub file: String,
}

#[derive(Debug, Serialize)]
pub struct Need {
    pub when: Terms,
    pub note: String,
}

#[derive(Debug, Serialize)]
pub struct ModOption {
    pub id: String,
    pub files: Vec<Placed>,
    pub when: Terms,
}

/// The bytes of a file `reads` matches.
pub type Bytes<'a> = dyn Fn(&str) -> Option<&'a [u8]> + 'a;

/// A yes-or-no choice's values, and a fact's (SPEC §5).
const YES: &str = "yes";
const NO: &str = "no";
const PRESENT: &str = "present";
const MISSING: &str = "missing";

/// Files Mod Manager merges into a DLC of its own once a mod is installed.
const MERGED: [&str; 7] = ["pmu", "sqm", "emm", "m3da", "m3cd", "m3gs", "m3to"];

/// Reads the artifact whose files are `paths`. `None`: it is no Mass Effect
/// mod, or an installer, which umodm reads (PLUGINS.md §7.1).
pub fn compile(paths: &[String], read: &Bytes<'_>) -> Result<Option<Mod>, String> {
    let mut found: Vec<&String> = paths
        .iter()
        .filter(|path| file_name(path).eq_ignore_ascii_case("moddesc.ini"))
        .collect();
    found.sort_by_key(|path| path.matches('/').count());
    let depth = |path: &str| path.matches('/').count();
    match found[..] {
        [] if has_installer(paths) => Ok(None),
        [] => bare(paths, read),
        [first, second, ..] if depth(first) == depth(second) => Err(format!(
            "it holds several mods ({}): stage the folder of the one you want",
            found
                .iter()
                .map(|p| p.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        [moddesc, ..] => {
            let bytes = read(moddesc).ok_or("moddesc.ini lies too deep in the archive")?;
            let root = &moddesc[..moddesc.len() - "moddesc.ini".len()];
            described(paths, root, &Ini::parse(bytes), read).map(Some)
        }
    }
}

fn has_installer(paths: &[String]) -> bool {
    paths.iter().any(|path| {
        let path = path.to_ascii_lowercase();
        let (folder, file) = path.rsplit_once('/').unwrap_or(("", &path));
        (folder == "fomod" || folder.ends_with("/fomod"))
            && (file == "moduleconfig.xml" || file.ends_with(".cs"))
    })
}

/// DLC folders with no `moddesc.ini`: a folder named `DLC_…` that holds a
/// mount file.
fn bare(paths: &[String], read: &Bytes<'_>) -> Result<Option<Mod>, String> {
    let mut mounts: BTreeMap<String, (&str, &str, Game)> = BTreeMap::new();
    for path in paths {
        let Some((folder, file)) = path.rsplit_once('/') else {
            continue;
        };
        let dlc = file_name(folder);
        if !is_mount(file) || !is_dlc(dlc) {
            continue;
        }
        let game = if file.eq_ignore_ascii_case("Mount.dlc") {
            mount::game_of(read(path).unwrap_or_default())
        } else if folder_files(paths, folder)
            .any(|rel| rel.to_ascii_lowercase().starts_with("cookedpc/"))
        {
            Err("the original Mass Effect")
        } else {
            Ok(Game::Le1)
        };
        let game = game.map_err(|other| {
            format!("{path} is for {other}, not the Legendary Edition: umodm cannot install it")
        })?;
        let known = mounts.insert(dlc.to_ascii_lowercase(), (folder, dlc, game));
        if let Some((other, ..)) = known {
            return Err(format!(
                "{other} and {folder} are two versions of one DLC: stage the folder of the one \
                 you want"
            ));
        }
    }
    let Some((_, &(_, first, _))) = mounts.iter().next() else {
        return Ok(None);
    };
    let mut compiled = Mod::default();
    if mounts.len() == 1 {
        first.clone_into(&mut compiled.name);
        compiled.id = slug(first);
    }
    let mut games = BTreeSet::new();
    for &(folder, dlc, game) in mounts.values() {
        for rel in folder_files(paths, folder) {
            let file = format!("{folder}/{rel}");
            let to = format!("{}/{rel}", dlc_folder(game, dlc));
            compiled.files.push(Placed { file, to });
        }
        compiled.provides.push(dlc.to_owned());
        if games.insert(game.folder()) {
            compiled.notes.push(loader_note(game));
        }
    }
    compiled.files.sort_by(|a, b| a.file.cmp(&b.file));
    priorities(&compiled.files.clone(), read, &mut compiled.metadata)?;
    Ok(Some(compiled))
}

/// A file one job or alternate installs.
struct Placement {
    /// What installs it, for its option's id.
    by: String,
    placed: Placed,
    when: Terms,
}

/// An alternate of `altdlc` or `altfiles`.
struct Alternate {
    descriptor: Struct,
    /// Whether it changes a DLC folder, rather than the game's own files.
    dlc: bool,
    id: String,
    /// The choice and value that pick it, by index; none when the plan does.
    pick: Option<(usize, usize)>,
    /// While it is applied.
    picked: Terms,
}

impl Alternate {
    fn name(&self) -> &str {
        name_of(&self.descriptor)
    }
}

/// A mod that has a `moddesc.ini`, being read.
struct Reader<'a> {
    ini: &'a Ini,
    game: Game,
    /// The files below the folder that holds it, by their path there, in
    /// lower case.
    files: BTreeMap<String, &'a str>,
    /// That folder's length in a path.
    root: usize,
    /// What each choice and fact can be.
    values: BTreeMap<String, Vec<String>>,
    base: Vec<Placement>,
    changes: Vec<Placement>,
    out: Mod,
}

fn described(paths: &[String], root: &str, ini: &Ini, read: &Bytes<'_>) -> Result<Mod, String> {
    let game = match ini.get("ModInfo", "game").unwrap_or("ME3") {
        "LE1" => Game::Le1,
        "LE2" => Game::Le2,
        "LE3" => Game::Le3,
        other => {
            return Err(format!(
                "its moddesc.ini says it is for {other}, not a game of the Legendary Edition \
                 (LE1, LE2 or LE3): umodm cannot install it"
            ));
        }
    };
    let name = ini.get("ModInfo", "modname").unwrap_or_default();
    let mut reader = Reader {
        ini,
        game,
        files: paths
            .iter()
            .filter_map(|path| Some((path.strip_prefix(root)?.to_ascii_lowercase(), path.as_str())))
            .collect(),
        root: root.len(),
        values: BTreeMap::new(),
        base: Vec::new(),
        changes: Vec::new(),
        out: Mod {
            id: slug(name),
            name: name.to_owned(),
            ..Mod::default()
        },
    };
    reader.custom_dlc()?;
    reader.basegame()?;
    reader.localization()?;
    reader.alternates()?;
    reader.relations();
    reader.unsupported();
    reader.finish(read)
}

impl<'a> Reader<'a> {
    /// The artifact's file at `path`, as `moddesc.ini` writes it.
    fn file(&self, path: &str) -> Result<&'a str, String> {
        self.files
            .get(&clean(path).to_ascii_lowercase())
            .copied()
            .ok_or_else(|| format!("moddesc.ini names {path}, which the archive lacks"))
    }

    /// The files of `folder`, each with its path there.
    fn folder(&self, folder: &str) -> Result<Vec<(&'a str, &'a str)>, String> {
        let below = match clean(folder) {
            folder if folder.is_empty() => folder,
            folder => format!("{}/", folder.to_ascii_lowercase()),
        };
        let found: Vec<(&str, &str)> = self
            .files
            .range(below.clone()..)
            .take_while(|(path, _)| path.starts_with(&below))
            .map(|(_, &path)| (path, &path[self.root + below.len()..]))
            .collect();
        if found.is_empty() {
            return Err(format!(
                "moddesc.ini names the folder {folder}, which the archive lacks"
            ));
        }
        Ok(found)
    }

    fn dlc(&self, path: &str) -> String {
        dlc_folder(self.game, &clean(path))
    }

    /// The game path of `path`, relative to its game's folder.
    fn target(&self, path: &str) -> String {
        let path = clean(path);
        let path = match path.split_once('/') {
            Some((first, rest)) if first.eq_ignore_ascii_case("BioGame") => {
                format!("BioGame/{rest}")
            }
            _ => path,
        };
        format!("game:{}/{path}", self.game.folder())
    }

    fn install(&mut self, by: &str, file: &str, to: String) {
        self.base.push(Placement {
            by: by.to_owned(),
            placed: Placed {
                file: file.to_owned(),
                to,
            },
            when: always(),
        });
    }

    fn custom_dlc(&mut self) -> Result<(), String> {
        for (source, folder) in self.dlc_folders() {
            for (file, rel) in self.folder(source)? {
                self.install("dlc", file, format!("{}/{rel}", self.dlc(folder)));
            }
        }
        Ok(())
    }

    /// `[CUSTOMDLC]`'s folders: in the archive, and in the game.
    fn dlc_folders(&self) -> Vec<(&'a str, &'a str)> {
        let sources = self.ini.list("CUSTOMDLC", "sourcedirs");
        let folders = self.ini.list("CUSTOMDLC", "destdirs");
        let folder = |at: usize, source| folders.get(at).copied().unwrap_or(source);
        sources
            .into_iter()
            .enumerate()
            .map(|(at, source)| (source, folder(at, source)))
            .collect()
    }

    fn basegame(&mut self) -> Result<(), String> {
        let ini = self.ini;
        let folders = ini
            .get("BASEGAME", "gamedirectorystructure")
            .is_some_and(|value| value.eq_ignore_ascii_case("true"));
        let moddir = ini.get("BASEGAME", "moddir").unwrap_or_default();
        for (from, to) in [
            ("newfiles", "replacefiles"),
            ("addfiles", "addfilestargets"),
        ] {
            let sources = ini.list("BASEGAME", from);
            let targets = ini.list("BASEGAME", to);
            if sources.len() != targets.len() {
                return Err(format!(
                    "moddesc.ini lists {} {from} but {} {to}",
                    sources.len(),
                    targets.len()
                ));
            }
            for (source, target) in sources.into_iter().zip(targets) {
                let source = format!("{moddir}/{source}");
                if folders {
                    for (file, rel) in self.folder(&source)? {
                        self.install("basegame", file, self.target(&format!("{target}/{rel}")));
                    }
                } else {
                    self.install("basegame", self.file(&source)?, self.target(target));
                }
            }
        }
        Ok(())
    }

    /// Text for another mod's DLC folder.
    fn localization(&mut self) -> Result<(), String> {
        let ini = self.ini;
        let Some(dlc) = ini.get("LOCALIZATION", "dlcname") else {
            return Ok(());
        };
        for file in ini.list("LOCALIZATION", "files") {
            let file = self.file(file)?;
            let to = format!("{}/CookedPCConsole/{}", self.dlc(dlc), file_name(file));
            self.install("localization", file, to);
        }
        self.out.depends.push(dlc.to_owned());
        Ok(())
    }

    /// The fact that says whether the DLC folder `dlc` is there.
    fn present(&mut self, dlc: &str) -> Terms {
        let id = format!("dlc/{}", dlc.to_ascii_lowercase());
        if !self.values.contains_key(&id) {
            self.values
                .insert(id.clone(), vec![PRESENT.into(), MISSING.into()]);
            self.out.facts.push(Fact {
                id: id.clone(),
                file: format!("{}/{}", self.dlc(dlc), self.game.mount()),
            });
        }
        is(&id, PRESENT)
    }

    fn missing(&mut self, dlc: &str) -> Terms {
        let present = self.present(dlc);
        not(&present, &self.values)
    }

    /// Whether the DLC an item of `ConditionalDLC` or `requireddlc` names is
    /// as it asks: there, or with a `-`, not there.
    fn asks(&mut self, item: &str) -> Terms {
        let dlc = Dlc::parse(item);
        if dlc.more {
            self.out.notes.push(format!(
                "it asks for a version or an option of {}: umodm only checks that it is there",
                dlc.name
            ));
        }
        if dlc.not {
            self.missing(dlc.name)
        } else {
            self.present(dlc.name)
        }
    }

    /// While an alternate the player does not pick is applied.
    fn condition(&mut self, alternate: &Struct) -> Terms {
        let condition = alternate.get("Condition").unwrap_or_default();
        let asked = list(alternate.get("ConditionalDLC").unwrap_or_default());
        let each: Vec<Terms> = asked.iter().map(|item| self.asks(item)).collect();
        let every = each.iter().fold(always(), |all, one| and(&all, one));
        let any = each.iter().cloned().fold(never(), or);
        let terms = match condition {
            "COND_ALWAYS" => Some(always()),
            _ if each.is_empty() => None,
            "COND_DLC_PRESENT" | "COND_ALL_DLC_PRESENT" | "COND_SPECIFIC_DLC_SETUP" => Some(every),
            "COND_ANY_DLC_PRESENT" => Some(any),
            "COND_ANY_DLC_NOT_PRESENT" => Some(not(&every, &self.values)),
            "COND_DLC_NOT_PRESENT" | "COND_ALL_DLC_NOT_PRESENT" => Some(not(&any, &self.values)),
            _ => None,
        };
        terms.unwrap_or_else(|| {
            self.out.notes.push(format!(
                "{:?} applies on {condition}, which umodm cannot check: left out",
                name_of(alternate)
            ));
            never()
        })
    }

    /// Reads every alternate: what picks it, then what it changes.
    fn alternates(&mut self) -> Result<(), String> {
        let ini = self.ini;
        let mut alternates: Vec<Alternate> = Vec::new();
        let mut taken = BTreeSet::new();
        let mut groups: BTreeMap<String, usize> = BTreeMap::new();
        for (header, key, dlc) in [
            ("CUSTOMDLC", "altdlc", true),
            ("CUSTOMDLC", "altfiles", true),
            ("BASEGAME", "altfiles", false),
        ] {
            let Some(value) = ini.get(header, key) else {
                continue;
            };
            for descriptor in structs(value).map_err(|e| format!("moddesc.ini's {key}: {e}"))? {
                let id = descriptor.get("OptionKey").unwrap_or(name_of(&descriptor));
                let id = unique(&mut taken, &slug(id));
                let manual = descriptor.get("Condition") == Some("COND_MANUAL");
                let group = descriptor.get("OptionGroup");
                let pick = if let Some(group) = group {
                    let at = *groups.entry(group.to_ascii_lowercase()).or_insert_with(|| {
                        self.out.choices.push(Choice {
                            id: unique(&mut taken, &slug(group)),
                            name: group.to_owned(),
                            ..Choice::default()
                        });
                        self.out.choices.len() - 1
                    });
                    let choice = &mut self.out.choices[at];
                    choice.values.push(Value {
                        id: id.clone(),
                        name: name_of(&descriptor).to_owned(),
                        about: descriptor.get("Description").unwrap_or_default().to_owned(),
                        ..Value::default()
                    });
                    Some((at, choice.values.len() - 1))
                } else if manual {
                    self.out.choices.push(Choice {
                        id: id.clone(),
                        name: name_of(&descriptor).to_owned(),
                        about: descriptor.get("Description").unwrap_or_default().to_owned(),
                        default: Some(NO.into()),
                        values: [YES, NO]
                            .map(|id| Value {
                                id: id.into(),
                                ..Value::default()
                            })
                            .into(),
                        ..Choice::default()
                    });
                    Some((self.out.choices.len() - 1, 0))
                } else {
                    None
                };
                alternates.push(Alternate {
                    descriptor,
                    dlc,
                    id,
                    pick,
                    picked: never(),
                });
            }
        }
        for choice in &self.out.choices {
            let ids = choice.values.iter().map(|value| value.id.clone()).collect();
            self.values.insert(choice.id.clone(), ids);
        }

        // What the plan decides, then what the player picks and may pick.
        let mut offered: Vec<Terms> = Vec::with_capacity(alternates.len());
        for alternate in &mut alternates {
            let descriptor = &alternate.descriptor;
            let mut when = match descriptor.get("Condition") {
                Some("COND_MANUAL") => always(),
                _ => self.condition(descriptor),
            };
            for item in list(descriptor.get("DLCRequirements").unwrap_or_default()) {
                when = and(&when, &self.asks(item));
            }
            alternate.picked = match alternate.pick {
                Some((choice, value)) => {
                    let choice = &self.out.choices[choice];
                    is(&choice.id, &choice.values[value].id)
                }
                None => when.clone(),
            };
            offered.push(when);
        }
        for (at, when) in offered.into_iter().enumerate() {
            self.offer(&mut alternates, at, &when)?;
        }
        for alternate in &alternates {
            self.apply(alternate)?;
        }
        Ok(())
    }

    /// Says when alternate `at` is offered and picked by default, which may
    /// follow others (`DependsOnKeys`).
    fn offer(
        &mut self,
        alternates: &mut [Alternate],
        at: usize,
        when: &Terms,
    ) -> Result<(), String> {
        let descriptor = &alternates[at].descriptor;
        let manual = descriptor.get("Condition") == Some("COND_MANUAL");
        // Each state of the others, with what it does to this one.
        let mut states: Vec<(Terms, &str)> = Vec::new();
        if let Some(keys) = descriptor.get("DependsOnKeys") {
            let mut met = always();
            for key in list(keys) {
                let (wanted, key) = match key.strip_prefix('-') {
                    Some(key) => (false, key),
                    None => (true, key.strip_prefix('+').unwrap_or(key)),
                };
                let other = alternates
                    .iter()
                    .find(|other| {
                        let own = other.descriptor.get("OptionKey");
                        own.is_some_and(|own| own.eq_ignore_ascii_case(key.trim()))
                    })
                    .ok_or_else(|| format!("moddesc.ini depends on {key}, an option it lacks"))?;
                let other = if wanted {
                    other.picked.clone()
                } else {
                    not(&other.picked, &self.values)
                };
                met = and(&met, &other);
            }
            let unmet = not(&met, &self.values);
            let action = |key| descriptor.get(key).unwrap_or("ACTION_ALLOW_SELECT");
            states.push((met, action("DependsOnMetAction")));
            states.push((unmet, action("DependsOnNotMetAction")));
        }
        let while_action = |test: &dyn Fn(&str) -> bool| {
            if states.iter().all(|(_, action)| test(action)) {
                return always();
            }
            let states = states.iter().filter(|(_, action)| test(action));
            states.fold(never(), |all, (state, _)| or(all, state.clone()))
        };
        let depends = !states.is_empty();
        let (pickable, refusable, checked) = if depends {
            (
                while_action(&|action| action != "ACTION_DISALLOW_SELECT"),
                while_action(&|action| action != "ACTION_DISALLOW_SELECT_CHECKED"),
                while_action(&|action| action.ends_with("_CHECKED")),
            )
        } else {
            (always(), always(), never())
        };
        let when = and(when, &pickable);
        let by_default = !depends && descriptor.is("CheckedByDefault");
        let image = descriptor
            .get("ImageAssetName")
            .and_then(|image| self.file(&format!("M3Images/{image}")).ok())
            .map(str::to_owned);
        let grouped = descriptor.get("OptionGroup").is_some();
        let Some((choice, value)) = alternates[at].pick else {
            alternates[at].picked = when;
            return Ok(());
        };
        let choice = &mut self.out.choices[choice];
        let unless_always = |terms: Terms| (terms != terms::always()).then_some(terms);
        let picked = &mut choice.values[value];
        picked.default_when = match (manual, checked) {
            (false, _) => Some(when.clone()),
            (true, checked) => (!checked.is_empty()).then_some(checked),
        };
        picked.when = unless_always(when);
        if by_default {
            choice.default = Some(picked.id.clone());
        }
        if grouped {
            picked.image = image;
        } else {
            choice.image = image;
            choice.values[1].when = unless_always(refusable);
        }
        Ok(())
    }

    /// Adds the files `alternate` installs, and takes out those it does not.
    fn apply(&mut self, alternate: &Alternate) -> Result<(), String> {
        let descriptor = &alternate.descriptor;
        let get = |key| descriptor.get(key).unwrap_or_default();
        let mut added: Vec<(&str, String)> = Vec::new();
        match get("ModOperation") {
            "OP_NOTHING" => {}
            "OP_ADD_CUSTOMDLC" | "OP_ADD_FOLDERFILES_TO_CUSTOMDLC" => {
                let to = self.dlc(get("ModDestDLC"));
                for (file, rel) in self.folder(get("ModAltDLC"))? {
                    added.push((file, format!("{to}/{rel}")));
                }
            }
            "OP_ADD_MULTILISTFILES_TO_CUSTOMDLC" | "OP_APPLY_MULTILISTFILES" => {
                let to = if alternate.dlc {
                    self.dlc(get("ModDestDLC"))
                } else {
                    self.target(get("MultiListTargetPath"))
                };
                let header = if alternate.dlc {
                    "CUSTOMDLC"
                } else {
                    "BASEGAME"
                };
                let key = format!("multilist{}", get("MultiListId"));
                for item in self.ini.list(header, &key) {
                    let file = self.file(&format!("{}/{item}", get("MultiListRootPath")))?;
                    let item = clean(item);
                    let rel = if descriptor.is("FlattenMultilistOutput") {
                        file_name(&item)
                    } else {
                        &item
                    };
                    added.push((file, format!("{to}/{rel}")));
                }
            }
            "OP_SUBSTITUTE" | "OP_INSTALL" => {
                let source = descriptor
                    .get("ModAltFile")
                    .or_else(|| descriptor.get("AltFile"))
                    .unwrap_or_default();
                added.push((self.file(source)?, self.changed(alternate, get("ModFile"))));
            }
            "OP_NOINSTALL" => {
                let target = self.changed(alternate, get("ModFile"));
                let left_out = not(&alternate.picked, &self.values);
                for placement in &mut self.base {
                    if placement.placed.to.eq_ignore_ascii_case(&target) {
                        placement.when = and(&placement.when, &left_out);
                    }
                }
            }
            "OP_APPLY_MERGEMODS" => {
                let merges = list(get("MergeFiles"));
                self.merge_note(&merges, Some(alternate.name()));
            }
            other => self.out.notes.push(format!(
                "{:?} does {other}, which umodm does not know: left out",
                alternate.name()
            )),
        }
        let placements = added.into_iter().map(|(file, to)| Placement {
            by: alternate.id.clone(),
            placed: Placed {
                file: file.to_owned(),
                to,
            },
            when: alternate.picked.clone(),
        });
        // A later alternate wins over an earlier one, and over the jobs: the
        // first file on a path wins (SPEC §5).
        self.changes.splice(0..0, placements);
        Ok(())
    }

    /// The game path of `path`, the file an alternate of `altfiles` changes:
    /// in a DLC folder, by its name in the archive or in the game.
    fn changed(&self, alternate: &Alternate, path: &str) -> String {
        if !alternate.dlc {
            return self.target(path);
        }
        let path = clean(path);
        let (first, rest) = path.split_once('/').unwrap_or((&path, ""));
        let folders = self.dlc_folders();
        let known = folders
            .iter()
            .find(|(source, _)| clean(source).eq_ignore_ascii_case(first));
        format!(
            "{}/{rest}",
            self.dlc(known.map_or(first, |(_, folder)| folder))
        )
    }

    /// What it needs, and what it cannot be with.
    fn relations(&mut self) {
        let ini = self.ini;
        let mut any = never();
        let mut names = Vec::new();
        for item in ini.list("ModInfo", "requireddlc") {
            if let Some(item) = item.strip_prefix('?') {
                any = or(any, self.asks(item));
                names.push(Dlc::parse(item).name);
                continue;
            }
            let dlc = Dlc::parse(item);
            if !dlc.not && dlc.name.to_ascii_uppercase().starts_with("DLC_MOD_") {
                self.out.depends.push(match dlc.at_least {
                    Some(version) => format!("{}@>={version}", dlc.name),
                    None => dlc.name.to_owned(),
                });
                if item.contains("optionkey") {
                    self.out.notes.push(format!(
                        "it needs an option of {}: umodm only checks that the mod is there",
                        dlc.name
                    ));
                }
            } else {
                let when = self.asks(item);
                let how = if dlc.not { "cannot be with" } else { "needs" };
                let note = format!("it {how} the DLC {}", dlc.name);
                self.out.needs.push(Need { when, note });
            }
        }
        if !names.is_empty() {
            let note = format!("it needs one of the DLC {}", names.join(", "));
            self.out.needs.push(Need { when: any, note });
        }
        let own: Vec<String> = self
            .dlc_folders()
            .into_iter()
            .map(|(_, folder)| folder.to_ascii_lowercase())
            .collect();
        for (key, why) in [
            ("incompatiblecustomdlc", "cannot be with"),
            ("outdatedcustomdlc", "takes the place of"),
        ] {
            for dlc in ini.list("CUSTOMDLC", key) {
                if !own.contains(&dlc.to_ascii_lowercase()) {
                    let when = self.missing(dlc);
                    let note = format!("it {why} the DLC {dlc}: remove that one");
                    self.out.needs.push(Need { when, note });
                }
            }
        }
    }

    fn merge_note(&mut self, merges: &[&str], by: Option<&str>) {
        if !merges.is_empty() {
            self.out.notes.push(format!(
                "{}{} changes objects inside the game's own packages, which only ME3Tweaks Mod \
                 Manager does: that part of the mod is missing",
                by.map(|by| format!("{by:?}: ")).unwrap_or_default(),
                merges.join(", ")
            ));
        }
    }

    /// Names what only Mod Manager does.
    fn unsupported(&mut self) {
        let ini = self.ini;
        self.merge_note(&ini.list("BASEGAME", "mergemods"), None);
        for header in ini.headers() {
            let known = [
                "ModManager",
                "ModInfo",
                "UPDATES",
                "CUSTOMDLC",
                "BASEGAME",
                "LOCALIZATION",
            ];
            if !known.iter().any(|known| known.eq_ignore_ascii_case(header)) {
                self.out.notes.push(format!(
                    "its [{header}] part is ME3Tweaks Mod Manager's to install: left out"
                ));
            }
        }
        let mut merged: Vec<&str> = self
            .base
            .iter()
            .chain(&self.changes)
            .map(|placement| file_name(&placement.placed.to))
            .filter(|name| {
                name.rsplit_once('.')
                    .is_some_and(|(_, end)| MERGED.iter().any(|m| end.eq_ignore_ascii_case(m)))
            })
            .collect();
        merged.sort_unstable();
        merged.dedup();
        if !merged.is_empty() {
            let note = format!(
                "ME3Tweaks Mod Manager merges {} with other mods' once installed; umodm does not, \
                 so the game does not see it",
                merged.join(", ")
            );
            self.out.notes.push(note);
        }
    }

    fn finish(mut self, read: &Bytes<'_>) -> Result<Mod, String> {
        let mut placements = self.changes;
        placements.append(&mut self.base);
        placements.retain(|placement| !placement.when.is_empty());
        if placements.is_empty() {
            return Err(match self.out.notes.first() {
                Some(note) => format!("umodm can install nothing of it: {note}"),
                None => "its moddesc.ini installs nothing".into(),
            });
        }
        let files: Vec<Placed> = placements.iter().map(|p| p.placed.clone()).collect();
        priorities(&files, read, &mut self.out.metadata)?;

        let version = self.ini.get("ModInfo", "modver").filter(|version| {
            let mut parts = version.split('.');
            parts.all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        });
        let mut folders: BTreeMap<String, (String, bool)> = BTreeMap::new();
        for file in &files {
            if let Some((dlc, rest)) = in_dlc(&file.to) {
                let known = folders.entry(dlc.to_ascii_lowercase());
                let (_, mounted) = known.or_insert_with(|| (dlc.to_owned(), false));
                *mounted |= is_mount(rest);
            }
        }
        for (dlc, mounted) in folders.into_values() {
            if mounted {
                self.out.provides.push(match version {
                    Some(version) => format!("{dlc}@{version}"),
                    None => dlc,
                });
            }
        }
        self.out.notes.push(loader_note(self.game));

        if self.out.choices.is_empty() && placements.iter().all(|p| p.when == always()) {
            let mut seen = BTreeSet::new();
            self.out.files = files;
            self.out
                .files
                .retain(|file| seen.insert(file.to.to_ascii_lowercase()));
            return Ok(self.out);
        }
        let mut taken = BTreeSet::new();
        let mut last: Option<String> = None;
        for placement in placements {
            match self.out.options.last_mut() {
                Some(option)
                    if last.as_ref() == Some(&placement.by) && option.when == placement.when =>
                {
                    option.files.push(placement.placed);
                }
                _ => self.out.options.push(ModOption {
                    id: unique(&mut taken, &placement.by),
                    files: vec![placement.placed],
                    when: placement.when,
                }),
            }
            last = Some(placement.by);
        }
        Ok(self.out)
    }
}

/// A DLC folder as a requirement names it: `DLC_MOD_EGM`, maybe with a sign
/// before it, and a version or options after it in parentheses or brackets.
struct Dlc<'a> {
    name: &'a str,
    not: bool,
    at_least: Option<&'a str>,
    /// It asks for more than being there.
    more: bool,
}

impl<'a> Dlc<'a> {
    fn parse(item: &'a str) -> Self {
        let (not, item) = match item.strip_prefix('-') {
            Some(item) => (true, item),
            None => (false, item.strip_prefix('+').unwrap_or(item)),
        };
        let end = item.find(['(', '[']).unwrap_or(item.len());
        let (name, more) = item.split_at(end);
        let version = match more.split_once("minversion=") {
            Some((_, version)) => version,
            None if more.starts_with('(') => &more[1..],
            None => "",
        };
        let digits = version
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(version.len());
        Self {
            name: name.trim(),
            not,
            at_least: Some(&version[..digits]).filter(|version| !version.is_empty()),
            more: !more.is_empty(),
        }
    }
}

/// Reads the mount priority of each DLC folder among `files`.
fn priorities(
    files: &[Placed],
    read: &Bytes<'_>,
    metadata: &mut BTreeMap<String, BTreeMap<String, i64>>,
) -> Result<(), String> {
    for Placed { file, to } in files {
        let Some((_, rest)) = in_dlc(to) else {
            continue;
        };
        let game = [Game::Le1, Game::Le2, Game::Le3]
            .into_iter()
            .find(|game| to.starts_with(&format!("game:{}/", game.folder())));
        if let Some(game) = game.filter(|game| rest.eq_ignore_ascii_case(game.mount())) {
            let priority = mount::priority(game, read(file).unwrap_or_default())
                .map_err(|error| format!("{file}: {error}"))?;
            metadata.insert(
                file.clone(),
                BTreeMap::from([("MountPriority".to_owned(), priority)]),
            );
        }
    }
    Ok(())
}

fn loader_note(game: Game) -> String {
    let (plugins, folder) = match game {
        Game::Le1 => ("AutoTOC and Autoload Enabler plugins", "ME1"),
        Game::Le2 => ("AutoTOC plugin", "ME2"),
        Game::Le3 => ("AutoTOC plugin", "ME3"),
    };
    format!(
        "the game finds its files through LE Bink Proxy and the {plugins} in \
         Game/{folder}/Binaries/Win64, which umodm does not install: ME3Tweaks Mod Manager does"
    )
}

/// The game path of the DLC folder `dlc`, or of a path in it.
fn dlc_folder(game: Game, dlc: &str) -> String {
    format!("game:{}/BioGame/DLC/{dlc}", game.folder())
}

/// The DLC folder a game path lies in, and its path there.
fn in_dlc(to: &str) -> Option<(&str, &str)> {
    let (_, rest) = to.split_once("/BioGame/DLC/")?;
    rest.split_once('/')
}

fn is_dlc(folder: &str) -> bool {
    folder
        .get(..4)
        .is_some_and(|start| start.eq_ignore_ascii_case("DLC_"))
}

/// The paths of the files of `folder`, relative to it.
fn folder_files<'a>(paths: &'a [String], folder: &'a str) -> impl Iterator<Item = &'a str> {
    paths
        .iter()
        .filter_map(move |path| path.strip_prefix(folder)?.strip_prefix('/'))
}

fn name_of(alternate: &Struct) -> &str {
    alternate.get("FriendlyName").unwrap_or("an alternate")
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A path as `moddesc.ini` writes it, with either slash, as umodm does.
fn clean(path: &str) -> String {
    path.split(['/', '\\'])
        .map(str::trim)
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>()
        .join("/")
}

/// `id`, or with a number after it when `taken` has it.
fn unique(taken: &mut BTreeSet<String>, id: &str) -> String {
    let id = if id.is_empty() { "option" } else { id };
    let mut name = id.to_owned();
    let mut n = 2;
    while !taken.insert(name.clone()) {
        name = format!("{id}-{n}");
        n += 1;
    }
    name
}

fn slug(text: &str) -> String {
    let words = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join("-").to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `Mount.dlc` of the third game.
    const MOUNT: &[u8] = &[1, 0, 0, 0, 1, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x88, 0x13];

    /// Compiles a mod of `ini` and `files`, each `Mount.dlc` being [`MOUNT`].
    fn read(ini: &str, files: &[&str]) -> Result<Mod, String> {
        let mut paths = vec!["moddesc.ini".to_owned()];
        paths.extend(files.iter().map(|file| (*file).to_owned()));
        let ini = format!("[ModInfo]\ngame=LE3\nmodname=M\n{ini}");
        let bytes = |path: &str| match path {
            "moddesc.ini" => Some(ini.as_bytes()),
            path => is_mount(file_name(path)).then_some(MOUNT),
        };
        compile(&paths, &bytes).map(Option::unwrap)
    }

    /// `<file> -> <path in the game's folder>` of each option, by its id.
    fn shown(m: &Mod) -> Vec<String> {
        let options = m.options.iter().flat_map(|option| {
            let line = |f: &Placed| format!("{}: {} -> {}", option.id, f.file, &f.to[14..]);
            option.files.iter().map(line)
        });
        options.collect()
    }

    #[test]
    fn a_later_alternate_wins_and_one_can_take_a_file_out() {
        let m = read(
            "[CUSTOMDLC]\nsourcedirs=src\ndestdirs=DLC_MOD_A\n\
             altfiles=((Condition=COND_DLC_NOT_PRESENT,ConditionalDLC=DLC_MOD_X,FriendlyName=one,\
             ModOperation=OP_SUBSTITUTE,ModFile=src/a.pcc,AltFile=alt\\\\a1.pcc),\
             (Condition=COND_ANY_DLC_PRESENT,ConditionalDLC=DLC_MOD_X;DLC_MOD_Y,FriendlyName=two,\
             ModOperation=OP_NOINSTALL,ModFile=DLC_MOD_A/b.pcc))\n\
             altdlc=(Condition=COND_SPECIFIC_DLC_SETUP,ConditionalDLC=+DLC_MOD_X;-DLC_MOD_Y,\
             FriendlyName=three,ModOperation=OP_ADD_FOLDERFILES_TO_CUSTOMDLC,ModAltDLC=alt,\
             ModDestDLC=DLC_MOD_A)\n",
            &["src/Mount.dlc", "src/a.pcc", "src/b.pcc", "alt/a1.pcc"],
        )
        .unwrap();
        assert_eq!(
            shown(&m),
            [
                "one: alt/a1.pcc -> BioGame/DLC/DLC_MOD_A/a.pcc",
                "three: alt/a1.pcc -> BioGame/DLC/DLC_MOD_A/a1.pcc",
                "dlc: src/a.pcc -> BioGame/DLC/DLC_MOD_A/a.pcc",
                "dlc-2: src/b.pcc -> BioGame/DLC/DLC_MOD_A/b.pcc",
                "dlc-3: src/Mount.dlc -> BioGame/DLC/DLC_MOD_A/Mount.dlc",
            ]
        );
        let (x, y) = ("dlc/dlc_mod_x", "dlc/dlc_mod_y");
        assert_eq!(m.options[0].when, is(x, MISSING));
        assert_eq!(m.options[1].when, and(&is(x, PRESENT), &is(y, MISSING)));
        assert_eq!(m.options[3].when, and(&is(x, MISSING), &is(y, MISSING)));
    }

    #[test]
    fn an_option_follows_the_ones_it_depends_on() {
        let m = read(
            "[CUSTOMDLC]\nsourcedirs=DLC_MOD_A\ndestdirs=DLC_MOD_A\n\
             altdlc=((Condition=COND_MANUAL,FriendlyName=Core,OptionKey=core,\
             ModOperation=OP_NOTHING,CheckedByDefault=true),\
             (Condition=COND_MANUAL,FriendlyName=Extra,OptionKey=extra,ModOperation=OP_NOTHING,\
             DependsOnKeys=+core,DependsOnMetAction=ACTION_ALLOW_SELECT_CHECKED,\
             DependsOnNotMetAction=ACTION_DISALLOW_SELECT))",
            &["DLC_MOD_A/Mount.dlc"],
        )
        .unwrap();
        assert_eq!(m.choices[0].default.as_deref(), Some(YES));
        let extra = &m.choices[1];
        assert_eq!(extra.default.as_deref(), Some(NO));
        assert_eq!(extra.values[0].when, Some(is("core", YES)));
        assert_eq!(extra.values[0].default_when, Some(is("core", YES)));
        assert_eq!(extra.values[1].when, None);
    }

    #[test]
    fn a_multilist_shares_files_and_a_folder_maps_to_the_game() {
        let m = read(
            "[BASEGAME]\nmoddir=base\ngamedirectorystructure=true\nnewfiles=cooked\n\
             replacefiles=BIOGame/CookedPCConsole\nmultilist1=x\\\\s.pcc;t.pcc\n\
             altfiles=(Condition=COND_MANUAL,FriendlyName=Pad,ModOperation=OP_APPLY_MULTILISTFILES,\
             MultiListRootPath=pad,MultiListTargetPath=BIOGame\\\\CookedPCConsole,MultiListId=1)",
            &["base/cooked/x/s.pcc", "pad/x/s.pcc", "pad/t.pcc"],
        )
        .unwrap();
        assert_eq!(
            shown(&m),
            [
                "pad: pad/x/s.pcc -> BioGame/CookedPCConsole/x/s.pcc",
                "pad: pad/t.pcc -> BioGame/CookedPCConsole/t.pcc",
                "basegame: base/cooked/x/s.pcc -> BioGame/CookedPCConsole/x/s.pcc",
            ]
        );
    }

    #[test]
    fn what_a_mod_needs_is_a_dependency_or_a_check() {
        let m = read(
            "requireddlc=DLC_MOD_EGM[minversion=0.99,optionkey=[option=A,uistring='a']];\
             DLC_HEN_PR;?DLC_MOD_P;?DLC_MOD_Q\n[CUSTOMDLC]\nsourcedirs=DLC_MOD_A\n\
             outdatedcustomdlc=DLC_MOD_A;DLC_MOD_Old\n[TEXTUREMODS]\nfiles=x.mem\n",
            &["DLC_MOD_A/Mount.dlc"],
        )
        .unwrap();
        assert_eq!(m.depends, ["DLC_MOD_EGM@>=0.99"]);
        let needs: Vec<&str> = m.needs.iter().map(|need| need.note.as_str()).collect();
        assert_eq!(
            needs,
            [
                "it needs the DLC DLC_HEN_PR",
                "it needs one of the DLC DLC_MOD_P, DLC_MOD_Q",
                "it takes the place of the DLC DLC_MOD_Old: remove that one",
            ]
        );
        assert_eq!(m.needs[1].when.len(), 2);
        assert!(
            m.notes[0].contains("an option of DLC_MOD_EGM"),
            "{:?}",
            m.notes
        );
        assert!(m.notes[1].contains("[TEXTUREMODS]"), "{:?}", m.notes);
        // With no choice to make, its files need no option.
        assert_eq!(m.files.len(), 1);
    }

    #[test]
    fn what_umodm_cannot_install_is_refused_by_name() {
        for (ini, files, says) in [
            (
                "[BASEGAME]\nmergemods=a.m3m",
                &[][..],
                "a.m3m changes objects",
            ),
            (
                "[CUSTOMDLC]\nsourcedirs=DLC_MOD_A",
                &[],
                "the folder DLC_MOD_A",
            ),
            (
                "[BASEGAME]\nnewfiles=a;b\nreplacefiles=a",
                &[],
                "2 newfiles but 1 replacefiles",
            ),
        ] {
            let error = read(ini, files).unwrap_err();
            assert!(error.contains(says), "{error}");
        }
        let none = |_: &str| None;
        let paths = |list: &[&str]| -> Vec<String> { list.iter().map(|p| p.to_string()).collect() };
        // The original trilogy's DLC, and what is no Mass Effect mod.
        let old = |_: &str| Some(&[0u8, 0, 0, 0][..]);
        let error = compile(&paths(&["DLC_MOD_B/Mount.dlc"]), &old).unwrap_err();
        assert!(error.contains("the original Mass Effect 2"), "{error}");
        let old = paths(&["DLC_MOD_C/AutoLoad.ini", "DLC_MOD_C/CookedPC/a.sfm"]);
        let error = compile(&old, &none).unwrap_err();
        assert!(error.contains("the original Mass Effect"), "{error}");
        assert!(compile(&paths(&["readme.txt"]), &none).unwrap().is_none());
        let installer = paths(&["fomod/ModuleConfig.xml", "DLC_MOD_C/AutoLoad.ini"]);
        assert!(compile(&installer, &none).unwrap().is_none());
    }
}
