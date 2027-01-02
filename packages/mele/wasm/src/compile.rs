//! The `moddesc` format: a Mass Effect mod, compiled to the Mod JSON umodm
//! reads (SPEC §12 `[[mod]]`).
//!
//! `moddesc.ini` says what ME3Tweaks Mod Manager installs: DLC folders
//! (`[CUSTOMDLC]`), files of the game itself (`[BASEGAME]`), and alternates,
//! which add, replace or leave out files when the player picks them or while
//! another DLC is there. A pick becomes a choice, and a DLC a fact, so the
//! plan decides again whenever the profile changes. An archive with no
//! `moddesc.ini` is its DLC folders, each for the game its mount file is for. One
//! with several is one mod, whose parts the player keeps or not (`several`).
//!
//! What it merges into files other mods change too becomes the mod's merges
//! (`merges`), which the `merge` transform applies.
//!
//! The format's own documentation says what each descriptor means:
//! https://github.com/ME3Tweaks/ME3TweaksModManager/tree/staticfiles/documentation

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::asi::{self, Plugin};
use crate::egm;
use crate::ini::{Ini, Struct, list, structs};
use crate::mems;
use crate::merges::{Installed, Merge, Merges, Starts, TextOption};
use crate::mount::{self, Game, is_mount};
use crate::several;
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
    #[serde(rename = "merge", skip_serializing_if = "Vec::is_empty")]
    pub merges: Vec<Merge>,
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
    #[serde(skip_serializing_if = "String::is_empty")]
    pub page: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<Terms>,
    pub values: Vec<Value>,
    /// The folder of the mod it is of, for an archive of several.
    #[serde(skip)]
    pub root: String,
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
    /// What picks it in Mod Manager.
    #[serde(skip)]
    pub by: By,
}

/// What picks a value of a choice in Mod Manager.
#[derive(Debug, Default, PartialEq, Eq)]
pub enum By {
    /// None of its options: no other value.
    #[default]
    Nothing,
    /// The option with this key.
    Option(String),
    /// The mod in this folder of the archive.
    Mod(String),
    /// Nothing there: the player alone does.
    Player,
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
pub const YES: &str = "yes";
pub const NO: &str = "no";
const PRESENT: &str = "present";
const MISSING: &str = "missing";

/// Reads the artifact whose files are `paths`. `None`: it is no Mass Effect
/// mod, or an installer, which umodm reads (PLUGINS.md §7.1). While `starts`
/// wants more, what it returns is not the whole mod yet.
pub fn compile(
    paths: &[String],
    read: &Bytes<'_>,
    starts: &Starts<'_>,
) -> Result<Option<Mod>, String> {
    let (textures, others): (Vec<String>, Vec<String>) =
        { paths.iter().cloned() }.partition(|path| mems::is_part(path));
    if textures.is_empty() {
        return packages(paths, read, starts);
    }
    if has_installer(paths) {
        return Ok(None);
    }
    mems::add(packages(&others, read, starts)?, &textures, &others, read)
}

/// Reads what the mod whose files are `paths` has besides textures in `.mem`.
fn packages(
    paths: &[String],
    read: &Bytes<'_>,
    starts: &Starts<'_>,
) -> Result<Option<Mod>, String> {
    let roots = several::roots(paths);
    if roots.is_empty() {
        return if has_installer(paths) {
            Ok(None)
        } else {
            bare(paths, read, starts)
        };
    }
    let mut mods = Vec::with_capacity(roots.len());
    for root in &roots {
        let moddesc = paths.iter().find(|path| {
            path.strip_prefix(root)
                .is_some_and(|rest| rest.eq_ignore_ascii_case("moddesc.ini"))
        });
        let bytes = moddesc.and_then(|path| read(path));
        let bytes = bytes.ok_or("moddesc.ini is in too many nested folders")?;
        mods.push((*root, Ini::parse(bytes)));
    }
    let compiled = |(root, ini): &(&str, Ini)| {
        if Some(LAUNCHER) == ini.get("ModInfo", "game") {
            return launcher(paths, root, ini);
        }
        described(paths, root, ini, read, starts)
    };
    if let [only] = &mods[..] {
        return compiled(only).map(Some);
    }
    let parts = mods.iter().map(|own| {
        let (root, ini) = own;
        let part = several::Part {
            root,
            game: ini.get("ModInfo", "game").unwrap_or("ME3"),
            name: ini.get("ModInfo", "modname").unwrap_or_default(),
        };
        (part, compiled(own))
    });
    several::together(parts.collect()).map(Some)
}

/// How `moddesc.ini` calls the program that starts the three games.
const LAUNCHER: &str = "LELAUNCHER";

/// The part of `moddesc.ini`, and the folder, of texts for the first game's packages.
const TEXTS: &str = "GAME1_EMBEDDED_TLK";

/// A mod of the games' launcher: the files of one folder, which take the place of its
/// own.
fn launcher(paths: &[String], root: &str, ini: &Ini) -> Result<Mod, String> {
    let moddir = clean(ini.get(LAUNCHER, "moddir").unwrap_or_default());
    let folder = match &*moddir {
        "" => return Err("nothing to install: moddesc.ini lists no files".into()),
        moddir => format!("{root}{moddir}/"),
    };
    let files = paths.iter().filter_map(|path| {
        let start = path.get(..folder.len())?;
        start.eq_ignore_ascii_case(&folder).then(|| Placed {
            file: path.clone(),
            to: format!("game:Game/Launcher/{}", &path[folder.len()..]),
        })
    });
    let files: Vec<Placed> = files.collect();
    if files.is_empty() {
        return Err(format!(
            "the folder {moddir}, listed in moddesc.ini, is missing from the archive"
        ));
    }
    let name = ini.get("ModInfo", "modname").unwrap_or_default();
    Ok(Mod {
        id: slug(name),
        name: name.to_owned(),
        files,
        ..Mod::default()
    })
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
fn bare(paths: &[String], read: &Bytes<'_>, starts: &Starts<'_>) -> Result<Option<Mod>, String> {
    let mut mounts: BTreeMap<String, (&str, &str, Game)> = BTreeMap::new();
    for path in paths {
        let Some(folder) = mount::mounted(path) else {
            continue;
        };
        let dlc = file_name(folder);
        if !is_dlc(dlc) {
            continue;
        }
        let game = if file_name(path).eq_ignore_ascii_case("Mount.dlc") {
            mount::game_of(read(path).unwrap_or_default())
        } else if folder_files(paths, folder)
            .any(|rel| rel.to_ascii_lowercase().starts_with("cookedpc/"))
        {
            Err("the original Mass Effect")
        } else {
            Ok(Game::Le1)
        };
        let game = game.map_err(|other| {
            format!("the mod is for {other}, not the Legendary Edition ({path})")
        })?;
        let known = mounts.insert(dlc.to_ascii_lowercase(), (folder, dlc, game));
        if let Some((other, ..)) = known {
            return Err(format!(
                "the archive contains two versions of one DLC ({other}, {folder}). Extract it, \
                 then add the one you want"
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
    for &(folder, dlc, game) in mounts.values() {
        let mut installed = Vec::new();
        for rel in folder_files(paths, folder).filter(|rel| !is_file_list(rel)) {
            let file = format!("{folder}/{rel}");
            let to = format!("{}/{rel}", dlc_folder(game, dlc));
            let when = always();
            installed.push(Installed {
                placed: Placed { file, to },
                when,
            });
        }
        let values = BTreeMap::new();
        let mut merges = Merges {
            game,
            installed: &installed,
            values: &values,
            any_name: false,
            read,
            out: Vec::new(),
            notes: Vec::new(),
        };
        merges.in_folders();
        merges.lists(starts);
        compiled.merges.append(&mut merges.out);
        compiled.notes.append(&mut merges.notes);
        compiled
            .files
            .extend(installed.into_iter().map(|file| file.placed));
        compiled.provides.push(dlc.to_owned());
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
    /// That folder: empty, or with a `/` at the end.
    folder: &'a str,
    /// What each choice and fact can be.
    values: BTreeMap<String, Vec<String>>,
    /// The DLC folders the mod itself brings.
    own: Vec<String>,
    base: Vec<Placement>,
    changes: Vec<Placement>,
    /// The merge files, in the order they apply, each while what holds.
    merges: Vec<(String, Terms)>,
    /// The files that change the first game's texts, each with its path in their folder,
    /// and the options that turn some on.
    texts: Vec<(&'a str, &'a str)>,
    text_options: Vec<TextOption>,
    /// Its alternates' names, each while what it is applied.
    named: Vec<(String, Terms)>,
    /// What writes the settings of Expanded Galaxy Mod.
    settings: Vec<Merge>,
    out: Mod,
}

fn described(
    paths: &[String],
    root: &str,
    ini: &Ini,
    read: &Bytes<'_>,
    starts: &Starts<'_>,
) -> Result<Mod, String> {
    let game = match ini.get("ModInfo", "game").unwrap_or("ME3") {
        "LE1" => Game::Le1,
        "LE2" => Game::Le2,
        "LE3" => Game::Le3,
        other => {
            return Err(format!(
                "the mod is for {other}, not the Legendary Edition (LE1, LE2 or LE3)"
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
        folder: root,
        values: BTreeMap::new(),
        own: Vec::new(),
        base: Vec::new(),
        changes: Vec::new(),
        merges: Vec::new(),
        texts: Vec::new(),
        text_options: Vec::new(),
        named: Vec::new(),
        settings: Vec::new(),
        out: Mod {
            id: game_slug(name, game),
            name: name.to_owned(),
            ..Mod::default()
        },
    };
    let folders = reader.dlc_folders().into_iter();
    reader.own = folders.map(|(_, folder)| clean(folder)).collect();
    reader.custom_dlc()?;
    reader.basegame()?;
    reader.localization()?;
    reader.texts()?;
    reader.alternates()?;
    reader.relations();
    reader.egm_settings();
    reader.unsupported();
    reader.finish(read, starts)
}

impl<'a> Reader<'a> {
    /// The artifact's file at `path`, as `moddesc.ini` writes it.
    fn file(&self, path: &str) -> Result<&'a str, String> {
        self.files
            .get(&clean(path).to_ascii_lowercase())
            .copied()
            .ok_or_else(|| format!("{path}, listed in moddesc.ini, is missing from the archive"))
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
                "the folder {folder}, listed in moddesc.ini, is missing from the archive"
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
        self.merge_files(&ini.list("BASEGAME", "mergemods"), &always(), None)
    }

    /// Merges the files `names` of the mod's `MergeMods` folder. They are
    /// placed where no game looks, as only the transform reads them.
    fn merge_files(
        &mut self,
        names: &[&str],
        when: &Terms,
        by: Option<&str>,
    ) -> Result<(), String> {
        for name in names {
            let file = self.file(&format!("MergeMods/{name}"))?;
            let to = self.target(&format!("MergeMods/{}", clean(name)));
            let placement = Placement {
                by: by.unwrap_or("merges").to_owned(),
                placed: Placed {
                    file: file.to_owned(),
                    to,
                },
                when: when.clone(),
            };
            // Several alternates may merge one file, each in its own order:
            // it is merged once, for the first of those that hold.
            let known = self.merges.iter().filter(|(known, _)| known == file);
            let new = known.fold(when.clone(), |new, (_, known)| {
                and(&new, &not(known, &self.values))
            });
            if !new.is_empty() {
                self.merges.push((file.to_owned(), new));
            }
            self.base.push(placement);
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

    /// Texts for the tables in the first game's packages. Only the transform reads them,
    /// as it does merge files.
    fn texts(&mut self) -> Result<(), String> {
        let used = self.ini.get(TEXTS, "usesfeature");
        if self.game != Game::Le1 || !used.is_some_and(|used| used.eq_ignore_ascii_case("true")) {
            return Ok(());
        }
        self.texts = self.folder(TEXTS)?;
        for (file, rel) in self.texts.clone() {
            let to = self.target(&format!("MergeMods/{TEXTS}/{rel}"));
            self.install("texts", file, to);
        }
        Ok(())
    }

    fn is_own(&self, dlc: &str) -> bool {
        self.own.iter().any(|own| own.eq_ignore_ascii_case(dlc))
    }

    /// The fact that says whether the DLC folder `dlc` is there. The mod's own
    /// never is: a condition on it asks for an older version, to update it in
    /// place, and umodm always installs a mod on the game as shipped.
    fn present(&mut self, dlc: &str) -> Terms {
        if self.is_own(dlc) {
            return never();
        }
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
        if dlc.more && !self.is_own(dlc.name) {
            self.out.notes.push(format!(
                "the mod needs a certain version or option of {}. Check that you have it",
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
                "the option {:?} was skipped because its condition is not supported ({condition})",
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
        let root = self.folder;
        for (header, key, dlc) in ALTERNATES {
            let Some(value) = ini.get(header, key) else {
                continue;
            };
            for descriptor in structs(value).map_err(|e| format!("moddesc.ini's {key}: {e}"))? {
                let id = descriptor.get("OptionKey").unwrap_or(name_of(&descriptor));
                let id = unique(&mut taken, &slug(id));
                let manual = is_picked(&descriptor);
                let group = descriptor.get("OptionGroup");
                let pick = if let Some(group) = group {
                    let at = *groups.entry(group.to_ascii_lowercase()).or_insert_with(|| {
                        self.out.choices.push(Choice {
                            id: unique(&mut taken, &slug(group)),
                            name: group.to_owned(),
                            root: root.to_owned(),
                            ..Choice::default()
                        });
                        self.out.choices.len() - 1
                    });
                    let choice = &mut self.out.choices[at];
                    choice.values.push(Value {
                        id: id.clone(),
                        name: name_of(&descriptor).to_owned(),
                        about: about(&descriptor),
                        by: By::Option(option_key(&descriptor)),
                        ..Value::default()
                    });
                    Some((at, choice.values.len() - 1))
                } else if manual {
                    self.out.choices.push(Choice {
                        id: id.clone(),
                        name: name_of(&descriptor).to_owned(),
                        about: about(&descriptor),
                        default: Some(NO.into()),
                        values: vec![
                            Value {
                                id: YES.into(),
                                by: By::Option(option_key(&descriptor)),
                                ..Value::default()
                            },
                            Value {
                                id: NO.into(),
                                ..Value::default()
                            },
                        ],
                        root: root.to_owned(),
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
        // One that can never be offered is no option at all.
        for (alternate, when) in alternates.iter_mut().zip(&offered) {
            if when.is_empty() {
                alternate.picked = never();
            }
        }
        for (at, when) in offered.into_iter().enumerate() {
            self.offer(&mut alternates, at, &when)?;
        }
        for choice in &mut self.out.choices {
            choice
                .values
                .retain(|value| value.when.as_ref().is_none_or(|when| !when.is_empty()));
        }
        self.out
            .choices
            .retain(|choice| choice.values.iter().any(|value| value.id != NO));
        for alternate in &alternates {
            self.apply(alternate)?;
        }
        let named = alternates.iter();
        let named = named.map(|known| (known.name().to_owned(), known.picked.clone()));
        self.named = named.collect();
        Ok(())
    }

    /// The choices of Expanded Galaxy Mod that its author's own program asks.
    fn egm_settings(&mut self) {
        let mount = format!("{}/{}", self.dlc(egm::DLC), self.game.mount());
        let mut files = self.base.iter().map(|placement| &placement.placed);
        let mount = files.find(|file| file.to.eq_ignore_ascii_case(&mount));
        let Some(mount) = mount.filter(|_| self.game == Game::Le3) else {
            return;
        };
        let (named, mount) = (std::mem::take(&mut self.named), mount.file.clone());
        let values = self.out.choices.iter_mut().flat_map(|own| &mut own.values);
        values.for_each(|value| value.about = egm::without_the_program(&value.about));
        let (choices, merges) = egm::settings(&named, &mount, &mut |dlc| self.present(dlc));
        self.out.choices.extend(choices);
        self.settings = merges;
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
                let (wanted, key) = wanted(key);
                let other = known_as(alternates, key)
                    .ok_or_else(|| format!("the option {key} is missing from moddesc.ini"))?;
                // Of options that each follow the other, as two that leave
                // each other out do, only the later follows.
                if other > at && follows(alternates, other, at) {
                    continue;
                }
                let other = &alternates[other];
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
            // One the player does not see is as its author checks it.
            alternates[at].picked = match (manual, depends) {
                (false, _) => when,
                (true, true) => and(&when, &checked),
                (true, false) if by_default => when,
                (true, false) => never(),
            };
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
                let files = list(get("MergeFiles"));
                self.merge_files(&files, &alternate.picked, Some(&alternate.id))?;
            }
            "OP_ENABLE_TLKMERGE_OPTIONKEY" => self.text_options.push(TextOption {
                key: get("LE1TLKOptionKey").to_owned(),
                name: alternate.name().to_owned(),
                when: alternate.picked.clone(),
            }),
            other => self.out.notes.push(format!(
                "the option {:?} was skipped because it is not supported ({other})",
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
                        "the mod needs an option of {}. Check that it is selected",
                        dlc.name
                    ));
                }
            } else {
                let when = self.asks(item);
                let note = if dlc.not {
                    apart(dlc.name)
                } else {
                    format!("the DLC {}", dlc.name)
                };
                self.out.needs.push(Need { when, note });
            }
        }
        if !names.is_empty() {
            let note = format!("one of these DLCs: {}", names.join(", "));
            self.out.needs.push(Need { when: any, note });
        }
        let own: Vec<String> = self
            .dlc_folders()
            .into_iter()
            .map(|(_, folder)| folder.to_ascii_lowercase())
            .collect();
        for key in ["incompatiblecustomdlc", "outdatedcustomdlc"] {
            for dlc in ini.list("CUSTOMDLC", key) {
                if !own.contains(&dlc.to_ascii_lowercase()) {
                    let when = self.missing(dlc);
                    let note = if key == "outdatedcustomdlc" {
                        format!("the DLC {dlc} to be removed (this mod replaces it)")
                    } else {
                        apart(dlc)
                    };
                    self.out.needs.push(Need { when, note });
                }
            }
        }
    }

    /// Names what only Mod Manager does.
    fn unsupported(&mut self) {
        let ini = self.ini;
        let plugins = ini.get("ASIMODS", "asimodstoinstall").map(structs);
        for plugin in plugins.into_iter().flatten().flatten() {
            let group = plugin.get("GroupID").unwrap_or_default();
            let known = group.parse().ok().and_then(asi::plugin);
            let name = match known {
                // It comes with the mods.
                Some(Plugin::Loader) => continue,
                Some(Plugin::File { name, .. }) => name,
                None => group,
            };
            self.out.notes.push(format!(
                "the mod also needs the plugin {name} from ME3Tweaks Mod Manager. umodm does not \
                 install it"
            ));
        }
        for header in ini.headers() {
            let known = [
                "ModManager",
                "ModInfo",
                "UPDATES",
                "CUSTOMDLC",
                "BASEGAME",
                "LOCALIZATION",
                "ASIMODS",
                "TEXTUREMODS",
                TEXTS,
            ];
            if !known.iter().any(|known| known.eq_ignore_ascii_case(header)) {
                self.out.notes.push(format!(
                    "the [{header}] part of the mod was not installed. It needs ME3Tweaks Mod \
                     Manager"
                ));
            }
        }
    }

    fn finish(mut self, read: &Bytes<'_>, starts: &Starts<'_>) -> Result<Mod, String> {
        let mut placements = self.changes;
        placements.append(&mut self.base);
        placements.retain(|p| !p.when.is_empty() && !is_file_list(&p.placed.to));
        if placements.is_empty() {
            return Err(match self.out.notes.first() {
                Some(note) => format!("nothing to install: {note}"),
                None => "nothing to install: moddesc.ini lists no files".into(),
            });
        }
        let files: Vec<Placed> = placements.iter().map(|p| p.placed.clone()).collect();
        priorities(&files, read, &mut self.out.metadata)?;

        let made_for = self.ini.get("ModManager", "cmmver");
        let made_for = made_for.and_then(|version| version.trim().parse::<f32>().ok());
        let installed: Vec<Installed> = placements
            .iter()
            .map(|p| Installed {
                placed: p.placed.clone(),
                when: p.when.clone(),
            })
            .collect();
        let mut merges = Merges {
            game: self.game,
            installed: &installed,
            values: &self.values,
            any_name: made_for.is_some_and(|version| version >= 9.2),
            read,
            out: Vec::new(),
            notes: Vec::new(),
        };
        merges.merge_files(&self.merges, starts);
        merges.in_folders();
        merges.lists(starts);
        merges.texts(&self.texts, &self.text_options, starts);
        self.out.merges = merges.out;
        self.out.merges.append(&mut self.settings);
        self.out.notes.append(&mut merges.notes);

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

/// The note of a need that the DLC `name` is not there. It follows "the mod needs".
fn apart(name: &str) -> String {
    format!("the DLC {name} to be removed (they do not work together)")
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

/// The game path of the DLC folder `dlc`, or of a path in it.
fn dlc_folder(game: Game, dlc: &str) -> String {
    format!("game:{}/BioGame/DLC/{dlc}", game.folder())
}

/// The DLC folder a game path lies in, and its path there.
pub fn in_dlc(to: &str) -> Option<(&str, &str)> {
    let (_, rest) = to.split_once("/BioGame/DLC/")?;
    rest.split_once('/')
}

fn is_dlc(folder: &str) -> bool {
    folder
        .get(..4)
        .is_some_and(|start| start.eq_ignore_ascii_case("DLC_"))
}

/// Whether a file is a folder's list of its files. AutoTOC writes each again
/// as the game starts.
fn is_file_list(path: &str) -> bool {
    file_name(path).eq_ignore_ascii_case("PCConsoleTOC.bin")
}

/// The paths of the files of `folder`, relative to it.
fn folder_files<'a>(paths: &'a [String], folder: &'a str) -> impl Iterator<Item = &'a str> {
    paths
        .iter()
        .filter_map(move |path| path.strip_prefix(folder)?.strip_prefix('/'))
}

/// A key of `DependsOnKeys`, and whether it is to be picked.
fn wanted(key: &str) -> (bool, &str) {
    match key.strip_prefix('-') {
        Some(key) => (false, key.trim()),
        None => (true, key.strip_prefix('+').unwrap_or(key).trim()),
    }
}

fn known_as(alternates: &[Alternate], key: &str) -> Option<usize> {
    let known = |other: &Alternate| option_key(&other.descriptor).eq_ignore_ascii_case(key);
    alternates.iter().position(known)
}

/// Whether the alternate `from` depends on `to`, itself or through others.
fn follows(alternates: &[Alternate], from: usize, to: usize) -> bool {
    let mut seen = vec![false; alternates.len()];
    let mut open = vec![from];
    while let Some(at) = open.pop() {
        if at == to {
            return true;
        }
        if std::mem::replace(&mut seen[at], true) {
            continue;
        }
        let keys = alternates[at].descriptor.get("DependsOnKeys");
        let keys = list(keys.unwrap_or_default()).into_iter();
        open.extend(keys.filter_map(|key| known_as(alternates, wanted(key).1)));
    }
    false
}

/// Where `moddesc.ini` lists its alternates, and whether those change a DLC folder.
const ALTERNATES: [(&str, &str, bool); 3] = [
    ("CUSTOMDLC", "altdlc", true),
    ("CUSTOMDLC", "altfiles", true),
    ("BASEGAME", "altfiles", false),
];

/// The key of every option `ini` has.
pub fn option_keys(ini: &Ini) -> Vec<String> {
    let listed = ALTERNATES
        .iter()
        .filter_map(|(header, key, _)| ini.get(header, key));
    let alternates = listed.flat_map(|value| structs(value).unwrap_or_default());
    alternates.map(|alternate| option_key(&alternate)).collect()
}

/// What other alternates know an alternate by: its key, else the CRC-32 of its
/// name and its group's, as Mod Manager makes it.
fn option_key(alternate: &Struct) -> String {
    if let Some(key) = alternate.get("OptionKey") {
        return key.to_owned();
    }
    let group = alternate.get("OptionGroup").unwrap_or_default();
    let text = format!("{}{group}", name_of(alternate));
    let bytes = text.encode_utf16().flat_map(u16::to_le_bytes);
    let crc = !bytes.fold(!0_u32, |crc, byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg())
        })
    });
    crc.to_le_bytes()
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect()
}

/// Whether the player picks `alternate` or not. One its author hides follows the others.
fn is_picked(alternate: &Struct) -> bool {
    alternate.get("Condition") == Some("COND_MANUAL") && !alternate.is("Hidden")
}

fn about(alternate: &Struct) -> String {
    let about = alternate.get("Description").unwrap_or_default();
    // Mod Manager's editor writes that where there is none.
    if about == "null" {
        String::new()
    } else {
        about.to_owned()
    }
}

fn name_of(alternate: &Struct) -> &str {
    alternate.get("FriendlyName").unwrap_or("an alternate")
}

pub fn file_name(path: &str) -> &str {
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
pub fn unique(taken: &mut BTreeSet<String>, id: &str) -> String {
    let id = if id.is_empty() { "option" } else { id };
    let mut name = id.to_owned();
    let mut n = 2;
    while !taken.insert(name.clone()) {
        name = format!("{id}-{n}");
        n += 1;
    }
    name
}

/// An id for the mod `name`: many a mod has one name in each of the games.
fn game_slug(name: &str, game: Game) -> String {
    let id = slug(name);
    let game = match game {
        Game::Le1 => "le1",
        Game::Le2 => "le2",
        Game::Le3 => "le3",
    };
    if id.split('-').any(|word| word == game) {
        return id;
    }
    format!("{id}-{game}").trim_start_matches('-').to_owned()
}

pub fn slug(text: &str) -> String {
    let words = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join("-").to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A `Mount.dlc` of the third game.
    const MOUNT: &[u8] = &[1, 0, 0, 0, 1, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x88, 0x13];

    /// Reads files whole, the start of one of `contents` too.
    fn compile(paths: &[String], read: &Bytes<'_>) -> Result<Option<Mod>, String> {
        let starts = Starts {
            sizes: &|_| 0,
            read: &|_| None,
            wanted: RefCell::default(),
        };
        super::compile(paths, read, &starts)
    }

    /// Compiles a mod of `ini` and `files`, each `Mount.dlc` being [`MOUNT`].
    fn read(ini: &str, files: &[&str]) -> Result<Mod, String> {
        let files: Vec<_> = files.iter().map(|&file| (file, &b""[..])).collect();
        holding(ini, &files)
    }

    /// The same, each file with its bytes.
    fn holding(ini: &str, files: &[(&str, &[u8])]) -> Result<Mod, String> {
        let mut paths = vec!["moddesc.ini".to_owned()];
        paths.extend(files.iter().map(|(file, _)| (*file).to_owned()));
        let ini = format!("[ModInfo]\ngame=LE3\nmodname=M\n{ini}");
        let known = |path: &str| files.iter().find(|(file, _)| *file == path);
        let bytes = |path: &str| match path {
            "moddesc.ini" => Some(ini.as_bytes()),
            path if mount::mounted(path).is_some() => Some(MOUNT),
            path => known(path).map(|&(_, bytes)| bytes),
        };
        let starts = Starts {
            sizes: &|path| known(path).map_or(0, |(_, bytes)| bytes.len() as u64),
            read: &|path| known(path).map(|&(_, bytes)| bytes),
            wanted: RefCell::default(),
        };
        super::compile(&paths, &bytes, &starts).map(Option::unwrap)
    }

    /// A merge file's start, up to its manifest's end.
    fn merge_file(manifest: &str) -> Vec<u8> {
        let mut out = b"M3MM\x01".to_vec();
        out.extend((manifest.len() as i32 + 1).to_le_bytes());
        out.extend(manifest.as_bytes());
        out.push(0);
        out
    }

    /// `<target> <records> <members>` of each merge, `?` for an optional one.
    fn merged(m: &Mod) -> Vec<String> {
        let line = |merge: &Merge| {
            let optional = if merge.optional { "?" } else { "" };
            let (records, members) = (merge.records.join("+"), merge.members.join("+"));
            format!("{}{optional} {records} {members}", &merge.target[22..])
        };
        m.merges.iter().map(line).collect()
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
            &[
                "src/CookedPCConsole/Mount.dlc",
                "src/a.pcc",
                "src/b.pcc",
                "alt/a1.pcc",
            ],
        )
        .unwrap();
        assert_eq!(
            shown(&m),
            [
                "one: alt/a1.pcc -> BioGame/DLC/DLC_MOD_A/a.pcc",
                "three: alt/a1.pcc -> BioGame/DLC/DLC_MOD_A/a1.pcc",
                "dlc: src/a.pcc -> BioGame/DLC/DLC_MOD_A/a.pcc",
                "dlc-2: src/b.pcc -> BioGame/DLC/DLC_MOD_A/b.pcc",
                "dlc-3: src/CookedPCConsole/Mount.dlc -> BioGame/DLC/DLC_MOD_A/CookedPCConsole/Mount.dlc",
            ]
        );
        let (x, y) = ("dlc/dlc_mod_x", "dlc/dlc_mod_y");
        assert_eq!(m.options[0].when, is(x, MISSING));
        assert_eq!(m.options[1].when, and(&is(x, PRESENT), &is(y, MISSING)));
        assert_eq!(m.options[3].when, and(&is(x, MISSING), &is(y, MISSING)));
    }

    #[test]
    fn merge_files_change_packages_under_their_choice() {
        let always_on = merge_file(
            r#"{"game":"LE3","files":[{"filename":"SFXGame.pcc","changes":[
                {"entryname":"B.C"},{"entryname":"A","addtoclassorreplace":
                {"scriptfilenames":["F.uc"]}}]}]}"#,
        );
        let picked = merge_file(
            r#"{"game":"LE3","files":[{"filename":"Startup_INT.pcc",
                "applytoalllocalizations":true,"changes":[{"entryname":"T"}]}]}"#,
        );
        let other = merge_file(r#"{"game":"LE2","files":[]}"#);
        let ini = "[BASEGAME]\nmergemods=a.m3m;c.m3m\n\
                   altfiles=(Condition=COND_MANUAL,FriendlyName=More,\
                   ModOperation=OP_APPLY_MERGEMODS,MergeFiles=b.m3m)\n";
        let files = [
            ("MergeMods/a.m3m", &*always_on),
            ("MergeMods/b.m3m", &*picked),
            ("MergeMods/c.m3m", &*other),
        ];
        let m = holding(ini, &files).unwrap();
        let shown = merged(&m);
        assert_eq!(shown.len(), 9);
        assert_eq!(
            shown[0],
            "CookedPCConsole/SFXGame.pcc A.F+B.C MergeMods/a.m3m"
        );
        assert_eq!(m.merges[0].when, None);
        assert_eq!(
            shown[1],
            "CookedPCConsole/Startup_DEU.pcc? T MergeMods/b.m3m"
        );
        assert_eq!(m.merges[1].when, Some(is("more", YES)));
        assert_eq!(
            m.notes,
            ["c.m3m was not installed: it is for another game (Le2)"]
        );
        assert!(m.options.iter().any(|option| {
            option.files[0].to == "game:Game/ME3/MergeMods/b.m3m" && option.when == is("more", YES)
        }));
    }

    #[test]
    fn a_merge_file_is_read_up_to_its_manifest_s_end() {
        let file = merge_file(&format!(
            "{{\"game\":\"LE3\",\"files\":[]{}}}",
            " ".repeat(70_000)
        ));
        let paths = ["moddesc.ini", "MergeMods/a.m3m"].map(str::to_owned);
        let ini = b"[ModInfo]\ngame=LE3\nmodname=M\n[BASEGAME]\nmergemods=a.m3m\n";
        let mut size = 0;
        for next in [65_536, file.len(), 0] {
            let starts = Starts {
                sizes: &|_| file.len() as u64 + 9,
                read: &|_| Some(&file[..size]),
                wanted: RefCell::default(),
            };
            super::compile(&paths, &|_| Some(&ini[..]), &starts).unwrap();
            let wanted = starts.wanted.take();
            assert_eq!(wanted.first().map_or(0, |&(_, size)| size as usize), next);
            size = next;
        }
    }

    #[test]
    fn a_dlc_s_files_merge_while_they_are_the_ones_installed() {
        let delta = b"[BioUI.ini SFXGame.X]\n+a=b\n";
        let textures = br#"{"game":"LE3","textures":[
            {"sourcepackage":"TO_A.pcc","textureifp":"A.B"},]}"#;
        let outfits = br#"{"game":"LE3","outfits":[
            {"henchname":"Liara","henchpackage":"BioH_Liara_9"}]}"#;
        let ini = "[ModManager]\ncmmver=9.0\n[CUSTOMDLC]\nsourcedirs=src\ndestdirs=DLC_MOD_A\n\
                   altfiles=((Condition=COND_MANUAL,FriendlyName=Other,ModOperation=OP_SUBSTITUTE,\
                   ModFile=src/CookedPCConsole/ConfigDelta-1.m3cd,AltFile=alt.m3cd),\
                   (Condition=COND_MANUAL,FriendlyName=Suit,ModOperation=OP_INSTALL,\
                   ModFile=src/CookedPCConsole/BioH_Liara_9.pcc,AltFile=suit.pcc))\n";
        let files: [(&str, &[u8]); 10] = [
            ("alt.m3cd", delta),
            ("suit.pcc", b""),
            ("src/CookedPCConsole/Mount.dlc", b""),
            ("src/CookedPCConsole/ConfigDelta-1.m3cd", delta),
            ("src/CookedPCConsole/SFXHenchImages_DLC_MOD_A.pcc", b""),
            ("src/CookedPCConsole/SquadmateMergeInfo.sqm", outfits),
            ("src/CookedPCConsole/TO_A.pcc", b""),
            ("src/CookedPCConsole/TextureOverride-1.m3to", textures),
            // Of any name only from Mod Manager 9.2 on, and of another game.
            ("src/CookedPCConsole/Other.sqm", outfits),
            ("src/CookedPCConsole/PlotManagerUpdate.pmu", b""),
        ];
        let m = holding(ini, &files).unwrap();
        let mut shown = merged(&m);
        assert!(m.notes.is_empty(), "{:?}", m.notes);
        let own =
            "DLC/DLC_MOD_A/CookedPCConsole/Default_DLC_MOD_A.bin DLC_MOD_A/ConfigDelta-1.m3cd";
        let picked = |value| Some(is("other", value));
        assert_eq!(shown[0], format!("{own} alt.m3cd"));
        assert_eq!(m.merges[0].when, picked(YES));
        assert_eq!(
            shown[1],
            format!("{own} src/CookedPCConsole/ConfigDelta-1.m3cd")
        );
        assert_eq!(m.merges[1].when, picked(NO));
        assert_eq!(
            shown.pop().unwrap(),
            "DLC/DLC_MOD_A/CombinedTextureOverrides.btp DLC_MOD_A/TextureOverride-1.m3to \
             src/CookedPCConsole/TextureOverride-1.m3to+src/CookedPCConsole/TO_A.pcc"
        );
        assert_eq!(
            shown.pop().unwrap(),
            "DLC/DLC_MOD_UMODM_TEXTURES/CombinedTextureOverrides.btp A.B \
             src/CookedPCConsole/TextureOverride-1.m3to"
        );
        // The mount, eight languages, the streams, conditions and settings.
        assert_eq!(shown.len(), 2 + 12);
        assert!(shown[2..].iter().all(|line| {
            line.starts_with("DLC/DLC_MOD_M3_MERGE/") && line.ends_with("SquadmateMergeInfo.sqm")
        }));
        assert_eq!(m.merges[2].when, Some(is("suit", YES)));
    }

    /// A mod for the first game with a DLC folder mounted at 5, one at 9 that a choice
    /// adds, both with a package of their own, and an option that turns texts on.
    const TEXT_MOD: &str = "[ModManager]\ncmmver=9.0\n[ModInfo]\ngame=LE1\nmodname=M\n\
        [CUSTOMDLC]\nsourcedirs=DLC_MOD_A\ndestdirs=DLC_MOD_A\n\
        altdlc=((Condition=COND_MANUAL,FriendlyName=More,ModOperation=OP_ENABLE_TLKMERGE_OPTIONKEY,\
        LE1TLKOptionKey=more),(Condition=COND_MANUAL,FriendlyName=None,\
        ModOperation=OP_ENABLE_TLKMERGE_OPTIONKEY,LE1TLKOptionKey=gone),\
        (Condition=COND_MANUAL,FriendlyName=Late,ModOperation=OP_ADD_CUSTOMDLC,\
        ModAltDLC=DLC_MOD_B,ModDestDLC=DLC_MOD_B))\n[GAME1_EMBEDDED_TLK]\nusesfeature=true\n";

    /// Compiles [`TEXT_MOD`] with `texts` in its folder of texts.
    fn with_texts(texts: &[(&str, &[u8])]) -> Mod {
        let mut files: Vec<(String, &[u8])> = vec![
            ("moddesc.ini".into(), TEXT_MOD.as_bytes()),
            (
                "DLC_MOD_A/AutoLoad.ini".into(),
                b"[ME1DLCMOUNT]\nModMount=5\n",
            ),
            ("DLC_MOD_A/CookedPCConsole/LVL/Lvl.pcc".into(), b""),
            (
                "DLC_MOD_B/AutoLoad.ini".into(),
                b"[ME1DLCMOUNT]\nModMount=9\n",
            ),
            ("DLC_MOD_B/CookedPCConsole/LVL.pcc".into(), b""),
        ];
        let texts = texts.iter();
        files.extend(texts.map(|&(name, bytes)| (format!("GAME1_EMBEDDED_TLK/{name}"), bytes)));
        let paths: Vec<String> = files.iter().map(|(path, _)| path.clone()).collect();
        let known = |path: &str| {
            let file = files.iter().find(|(file, _)| file == path);
            file.map(|&(_, bytes)| bytes)
        };
        let starts = Starts {
            sizes: &|path| known(path).map_or(0, |bytes| bytes.len() as u64),
            read: &known,
            wanted: RefCell::default(),
        };
        super::compile(&paths, &known, &starts).unwrap().unwrap()
    }

    #[test]
    fn texts_go_to_the_copy_of_the_package_the_game_loads() {
        let files = [
            "Lvl.a_D.tlk.xml",
            "Lvl.a_D.tlk_M.xml",
            "more/Other_FR.b.xml",
            "odd.xml",
        ];
        let m = with_texts(&files.map(|file| (file, &b""[..])));
        let own = "GAME1_EMBEDDED_TLK/Lvl.a_D.tlk.xml+GAME1_EMBEDDED_TLK/Lvl.a_D.tlk_M.xml";
        assert_eq!(
            merged(&m),
            [
                format!("DLC/DLC_MOD_B/CookedPCConsole/LVL.pcc a_D.tlk+a_D.tlk_M {own}"),
                format!("DLC/DLC_MOD_A/CookedPCConsole/LVL/Lvl.pcc a_D.tlk+a_D.tlk_M {own}"),
                "CookedPCConsole/Other_FR.pcc? b GAME1_EMBEDDED_TLK/more/Other_FR.b.xml".into(),
            ]
        );
        let whens: Vec<_> = m.merges.iter().map(|merge| merge.when.clone()).collect();
        assert_eq!(
            whens,
            [
                Some(is("late", YES)),
                Some(is("late", NO)),
                Some(is("more", YES))
            ]
        );
        assert_eq!(m.merges[0].order.entry.as_deref(), Some("DLC_MOD_B"));
        assert_eq!(m.merges[2].order.plane, "le1_game");
        assert_eq!(m.notes.len(), 2, "{:?}", m.notes);
        assert!(m.notes[0].starts_with("odd.xml was not installed"));
        assert!(m.notes[1].starts_with("the option \"None\" changes no texts"));
    }

    #[test]
    fn a_merge_takes_only_its_own_texts_of_a_packed_file() {
        use crate::merge::tests::{packed_texts, texts_xml};
        let xml = || texts_xml(&[(1, "a")]);
        let all = [
            ("Alone.a.xml", 0xFF, xml()),
            ("Lvl.a.xml", 0, xml()),
            ("Alone.b.xml", 0xFF, xml()),
        ];
        let packed = packed_texts(&all, &["more", "gone"]);
        let m = with_texts(&[("CombinedTLKMergeData.m3za", &packed), ("Lvl.a.xml", b"")]);
        let file = "GAME1_EMBEDDED_TLK/CombinedTLKMergeData.m3za";
        assert_eq!(
            merged(&m),
            [
                format!("CookedPCConsole/Alone.pcc? a+b {file}"),
                format!("DLC/DLC_MOD_B/CookedPCConsole/LVL.pcc a {file}"),
                format!("DLC/DLC_MOD_A/CookedPCConsole/LVL/Lvl.pcc a {file}"),
            ]
        );
        let parts = &m.merges[0].parts;
        assert!(parts.len() == 3 && parts[0].offset == 0, "{parts:?}");
        assert!(parts[1].offset == parts[0].length + 4 && parts[2].offset > parts[1].offset);
        assert!(
            m.notes.len() == 1 && m.notes[0].contains("\"None\""),
            "{:?}",
            m.notes
        );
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
            &["DLC_MOD_A/CookedPCConsole/Mount.dlc"],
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
    fn an_option_its_author_hides_follows_the_others_and_is_no_choice() {
        let m = read(
            "[CUSTOMDLC]\nsourcedirs=DLC_MOD_A\n[BASEGAME]\n\
             altfiles=((Condition=COND_MANUAL,FriendlyName=Core,OptionKey=core,\
             Description=null,ModOperation=OP_NOTHING),\
             (Condition=COND_MANUAL,FriendlyName=Extra,Hidden=true,ModOperation=OP_INSTALL,\
             ModFile=a.pcc,AltFile=a.pcc,\
             DependsOnKeys=+core,DependsOnMetAction=ACTION_DISALLOW_SELECT_CHECKED,\
             DependsOnNotMetAction=ACTION_DISALLOW_SELECT))\n\
             [ASIMODS]\nasimodstoinstall=((GroupID=87),(GroupID=46),(GroupID=999))",
            &["DLC_MOD_A/a.pcc", "a.pcc"],
        )
        .unwrap();
        assert_eq!(m.choices.len(), 1);
        assert_eq!(m.choices[0].about, "");
        let extra = m.options.iter().find(|option| option.id == "extra");
        assert_eq!(extra.unwrap().when, is("core", YES));
        // The loader comes with the mods, and the others are named.
        assert_eq!(m.notes.len(), 2);
        assert!(m.notes[0].contains("PNGScreenshots") && m.notes[1].contains("999"));
    }

    #[test]
    fn of_two_options_that_leave_each_other_out_the_later_follows() {
        let one = |key: &str, other: &str| {
            format!(
                "(Condition=COND_MANUAL,FriendlyName={key},OptionKey={key},DependsOnKeys=-{other},\
                 DependsOnMetAction=ACTION_ALLOW_SELECT,\
                 DependsOnNotMetAction=ACTION_DISALLOW_SELECT,ModOperation=OP_NOTHING)"
            )
        };
        let ini = format!(
            "[CUSTOMDLC]\nsourcedirs=DLC_MOD_A\naltdlc=({},{})\n",
            one("alt", "classic"),
            one("classic", "alt")
        );
        let m = read(&ini, &["DLC_MOD_A/a.pcc"]).unwrap();
        assert_eq!(m.id, "m-le3");
        let when = |choice: usize| m.choices[choice].values[0].when.clone();
        assert_eq!(when(0), None);
        assert_eq!(when(1), Some(is("alt", NO)));
    }

    #[test]
    fn a_mod_is_always_installed_afresh() {
        let one = |condition: &str, file: &str| {
            format!(
                "(Condition={condition},ConditionalDLC=DLC_MOD_A[maxversion=1.0],\
                 FriendlyName={file},OptionGroup=Update,ModOperation=OP_INSTALL,\
                 ModFile={file},AltFile={file})"
            )
        };
        let ini = format!(
            "[CUSTOMDLC]\nsourcedirs=DLC_MOD_A\ndestdirs=DLC_MOD_A\n[BASEGAME]\naltfiles=({},{})\n",
            one("COND_DLC_PRESENT", "old.pcc"),
            one("COND_DLC_NOT_PRESENT", "new.pcc")
        );
        let m = read(&ini, &["DLC_MOD_A/a.pcc", "old.pcc", "new.pcc"]).unwrap();
        assert!(m.facts.is_empty());
        let values: Vec<_> = m.choices[0].values.iter().map(|value| &*value.id).collect();
        assert_eq!(values, ["new-pcc"]);
        assert!(
            m.options
                .iter()
                .all(|option| option.files[0].file != "old.pcc")
        );
    }

    #[test]
    fn merge_files_keep_the_order_of_the_alternate_that_applies_them() {
        let one = |name: &str, dlc: &str, files: &str| {
            format!(
                "(Condition=COND_DLC_PRESENT,ConditionalDLC={dlc},FriendlyName={name},\
                 ModOperation=OP_APPLY_MERGEMODS,MergeFiles={files})"
            )
        };
        let ini = format!(
            "[CUSTOMDLC]\nsourcedirs=DLC_MOD_A\ndestdirs=DLC_MOD_A\n\
             [BASEGAME]\naltfiles=({},{},{})\n",
            one("update", "DLC_MOD_A", "b.m3m;a.m3m"),
            one("x", "DLC_MOD_X", "a.m3m;b.m3m"),
            one("y", "DLC_MOD_Y", "b.m3m"),
        );
        let file = merge_file(
            r#"{"game":"LE3","files":[{"filename":"SFXGame.pcc","changes":[{"entryname":"A"}]}]}"#,
        );
        let files = [
            ("DLC_MOD_A/a.pcc", &b""[..]),
            ("MergeMods/a.m3m", &*file),
            ("MergeMods/b.m3m", &*file),
        ];
        let m = holding(&ini, &files).unwrap();
        let shown = m.merges.iter().map(|merge| {
            let when = merge.when.clone().unwrap();
            (&*merge.members[0], when)
        });
        let (x, y) = ("dlc/dlc_mod_x", "dlc/dlc_mod_y");
        assert_eq!(
            shown.collect::<Vec<_>>(),
            [
                ("MergeMods/a.m3m", is(x, PRESENT)),
                ("MergeMods/b.m3m", is(x, PRESENT)),
                ("MergeMods/b.m3m", and(&is(y, PRESENT), &is(x, MISSING))),
            ]
        );
    }

    #[test]
    fn an_option_without_a_key_has_one_made_of_its_name() {
        let ini = "[BASEGAME]\naltfiles=((Condition=COND_MANUAL,FriendlyName=LE3 Community Patch,\
                   ModOperation=OP_NOTHING),(Condition=COND_MANUAL,FriendlyName=Two,\
                   DependsOnKeys=+39AC4138,DependsOnNotMetAction=ACTION_DISALLOW_SELECT,\
                   ModOperation=OP_INSTALL,AltFile=a,ModFile=a))\n";
        let m = read(ini, &["a"]).unwrap();
        let picked = m.choices[1].values[0].when.as_ref();
        assert_eq!(picked, Some(&is("le3-community-patch", YES)));
    }

    #[test]
    fn a_folder_s_own_list_of_files_is_left_out() {
        let paths = ["Mount.dlc", "CookedPCConsole/Mount.dlc", "PCConsoleTOC.bin"];
        let paths = paths.map(|path| format!("DLC_MOD_A/{path}"));
        let kept = |m: &Mod| m.files.iter().all(|file| !is_file_list(&file.to));
        let ini = "[CUSTOMDLC]\nsourcedirs=DLC_MOD_A\ndestdirs=DLC_MOD_A";
        let m = read(ini, &paths.each_ref().map(String::as_str)).unwrap();
        assert!(m.files.len() == 2 && kept(&m), "{:?}", shown(&m));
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
             outdatedcustomdlc=DLC_MOD_A;DLC_MOD_Old\n[HEADMORPHS]\nfiles=x.me3headmorph\n",
            &["DLC_MOD_A/CookedPCConsole/Mount.dlc"],
        )
        .unwrap();
        assert_eq!(m.depends, ["DLC_MOD_EGM@>=0.99"]);
        let needs: Vec<&str> = m.needs.iter().map(|need| need.note.as_str()).collect();
        assert_eq!(
            needs,
            [
                "the DLC DLC_HEN_PR",
                "one of these DLCs: DLC_MOD_P, DLC_MOD_Q",
                "the DLC DLC_MOD_Old to be removed (this mod replaces it)",
            ]
        );
        assert_eq!(m.needs[1].when.len(), 2);
        assert!(
            m.notes[0].contains("an option of DLC_MOD_EGM"),
            "{:?}",
            m.notes
        );
        assert!(m.notes[1].contains("[HEADMORPHS]"), "{:?}", m.notes);
        // With no choice to make, its files need no option.
        assert_eq!(m.files.len(), 1);
    }

    #[test]
    fn what_umodm_cannot_install_is_refused_by_name() {
        for (ini, files, says) in [
            (
                "[BASEGAME]\nmergemods=a.m3m",
                &[][..],
                "MergeMods/a.m3m, listed in moddesc.ini, is missing",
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
        let error = compile(&paths(&["DLC_MOD_B/CookedPC/Mount.dlc"]), &old).unwrap_err();
        assert!(error.contains("the original Mass Effect 2"), "{error}");
        let old = paths(&["DLC_MOD_C/AutoLoad.ini", "DLC_MOD_C/CookedPC/a.sfm"]);
        let error = compile(&old, &none).unwrap_err();
        assert!(error.contains("the original Mass Effect"), "{error}");
        assert!(compile(&paths(&["readme.txt"]), &none).unwrap().is_none());
        let installer = paths(&["fomod/ModuleConfig.xml", "DLC_MOD_C/AutoLoad.ini"]);
        assert!(compile(&installer, &none).unwrap().is_none());
    }
}
