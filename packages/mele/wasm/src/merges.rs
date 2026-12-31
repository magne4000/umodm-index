//! What a mod merges into files other mods change too: its merge files
//! (`.m3m`), and the files Mod Manager reads in the DLC folders it installs.
//! https://github.com/ME3Tweaks/ME3TweaksModManager/tree/staticfiles/documentation

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde::Serialize;

use crate::compile::{Bytes, Placed, file_name, in_dlc};
use crate::merge::extra::FOLDER;
use crate::merge::squad::{self, LAST_MISSION};
use crate::merge::{config, global_shaders, m3m, package, plots, tables, textures};
use crate::mount::Game;
use crate::terms::{Terms, always, and, is_always, never, not, or};

/// Records of the mod merged into one of the game's files (SPEC §12).
#[derive(Debug, Serialize)]
pub struct Merge {
    pub target: String,
    pub records: Vec<String>,
    pub members: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<Terms>,
    pub order: Order,
}

/// What ranks a merge among the others of its target (SPEC §7).
#[derive(Debug, PartialEq, Serialize)]
pub struct Order {
    pub plane: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
}

/// The start of a merge file, which holds its manifest.
const START: u64 = 0x1_0000;

/// The starts of large files, read as they turn out to be needed.
pub struct Starts<'a> {
    pub sizes: &'a dyn Fn(&str) -> u64,
    /// The bytes read of a file so far, from its start.
    pub read: &'a dyn Fn(&str) -> Option<&'a [u8]>,
    /// What to read next: files, and how much of each.
    pub wanted: RefCell<Vec<(String, u64)>>,
}

impl Starts<'_> {
    /// The manifest of a merge file; none until enough of it is read.
    fn manifest(&self, file: &str) -> Option<Result<String, String>> {
        let bytes = (self.read)(file).unwrap_or_default();
        let size = (self.sizes)(file);
        let needed = match m3m::start_size(bytes) {
            Some(needed) => needed.min(size),
            None => START.min(size),
        };
        if (bytes.len() as u64) < needed {
            self.wanted.borrow_mut().push((file.to_owned(), needed));
            return None;
        }
        Some(m3m::manifest(bytes))
    }
}

/// A file the mod installs, while `when` holds.
pub struct Installed {
    pub placed: Placed,
    pub when: Terms,
}

pub struct Merges<'a, 'b> {
    pub game: Game,
    /// The files it installs, of two on one path the first one's winning.
    pub installed: &'a [Installed],
    /// What each choice and fact can be.
    pub values: &'a BTreeMap<String, Vec<String>>,
    /// Whether Mod Manager merges files of any name, as it does for a mod
    /// made for its version 9.2 or later.
    pub any_name: bool,
    pub read: &'a Bytes<'b>,
    pub out: Vec<Merge>,
    pub notes: Vec<String>,
}

/// How many ways a merge's files may come together, before it is left out.
const WAYS: usize = 64;

impl Merges<'_, '_> {
    /// `dlc`: the DLC folder it comes from, which its mount priority ranks as
    /// Mod Manager does; none for a merge file, which the user's order ranks.
    fn add(
        &mut self,
        target: &str,
        dlc: Option<&str>,
        records: Vec<String>,
        members: &[String],
        when: &Terms,
    ) {
        if when.is_empty() {
            return;
        }
        let game = match self.game {
            Game::Le1 => "le1",
            Game::Le2 => "le2",
            Game::Le3 => "le3",
        };
        let kind = if dlc.is_some() { "dlc" } else { "game" };
        self.out.push(Merge {
            target: format!("game:{}/BioGame/{target}", self.game.folder()),
            records,
            members: members.to_vec(),
            optional: false,
            when: (!is_always(when)).then(|| when.clone()),
            order: Order {
                plane: format!("{game}_{kind}"),
                entry: dlc.map(str::to_owned),
            },
        });
    }

    /// The merge files, each with its path in the archive and while what it
    /// is merged.
    pub fn merge_files(&mut self, files: &[(String, Terms)], starts: &Starts<'_>) {
        for (file, when) in files {
            let Some(manifest) = starts.manifest(file) else {
                continue;
            };
            if let Err(error) = manifest.and_then(|text| self.merge_file(file, &text, when)) {
                self.notes
                    .push(format!("{} was not installed: {error}", file_name(file)));
            }
        }
    }

    fn merge_file(&mut self, file: &str, manifest: &str, when: &Terms) -> Result<(), String> {
        let (game, packages) = m3m::files(manifest)?;
        if game != self.package_game() {
            return Err(format!("it is for another game ({game:?})"));
        }
        // One name in a manifest may come twice.
        let mut targets: BTreeMap<String, (bool, Vec<String>)> = BTreeMap::new();
        for package in &packages {
            let records = package
                .changes
                .iter()
                .flat_map(|change| match &change.members {
                    Some(members) => {
                        let names = members.files.iter().map(|name| {
                            let stem = name.rsplit_once('.').map_or(&**name, |(stem, _)| stem);
                            format!("{}.{stem}", change.entry)
                        });
                        names.collect()
                    }
                    None => vec![change.entry.clone()],
                });
            let records: Vec<String> = records.collect();
            for (name, optional) in package.targets(game) {
                let known = targets.entry(name).or_insert((optional, Vec::new()));
                known.0 &= optional;
                known.1.extend(records.iter().cloned());
            }
        }
        for (name, (optional, mut records)) in targets {
            records.sort_unstable();
            records.dedup();
            let members = [file.to_owned()];
            self.add(
                &format!("CookedPCConsole/{name}"),
                None,
                records,
                &members,
                when,
            );
            if let Some(last) = self.out.last_mut() {
                last.optional = optional;
            }
        }
        Ok(())
    }

    fn package_game(&self) -> package::Game {
        match self.game {
            Game::Le1 => package::Game::Le1,
            Game::Le2 => package::Game::Le2,
            Game::Le3 => package::Game::Le3,
        }
    }

    /// The files Mod Manager merges once the DLC folders that hold them are
    /// installed.
    pub fn in_folders(&mut self) {
        // Those of one folder apply in the order of their names.
        let installed = self.installed;
        let mut files: Vec<(usize, &Installed)> = installed.iter().enumerate().collect();
        files.sort_by_cached_key(|(_, file)| file.placed.to.to_lowercase());
        for (at, file) in files {
            let Some((dlc, rest)) = in_dlc(&file.placed.to) else {
                continue;
            };
            let Some(name) = rest
                .strip_prefix("CookedPCConsole/")
                .filter(|n| !n.contains('/'))
            else {
                continue;
            };
            let Some(kind) = self.kind(dlc, name) else {
                continue;
            };
            let when = self.effective(at);
            if when.is_empty() {
                continue;
            }
            if let Err(error) = self.in_folder(kind, dlc, name, &file.placed.file, &when) {
                self.notes
                    .push(format!("{name} was not installed: {error}"));
            }
        }
    }

    /// The kind of a file Mod Manager merges, by its name in a DLC folder.
    fn kind(&self, dlc: &str, name: &str) -> Option<&'static str> {
        const KINDS: [(&str, &str); 7] = [
            ("pmu", "PlotManagerUpdate"),
            ("sqm", "SquadmateMergeInfo"),
            ("emm", "EmailMergeInfo"),
            ("m3gs", ""),
            ("m3cd", "ConfigDelta-"),
            ("m3da", ""),
            ("m3to", "TextureOverride-"),
        ];
        let (stem, end) = name.rsplit_once('.')?;
        let &(kind, named) = KINDS
            .iter()
            .find(|(kind, _)| end.eq_ignore_ascii_case(kind))?;
        let starts = |with: &str| {
            stem.get(..with.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(with))
        };
        let merged = match kind {
            "pmu" => self.game != Game::Le3 && (self.any_name || stem.eq_ignore_ascii_case(named)),
            "sqm" => self.game != Game::Le1 && (self.any_name || stem.eq_ignore_ascii_case(named)),
            "emm" => self.game == Game::Le2 && (self.any_name || stem.eq_ignore_ascii_case(named)),
            "m3gs" => self.any_name && global_shaders::number(name).is_some(),
            "m3da" => self.game == Game::Le1 && starts(&format!("{dlc}-")),
            _ => starts(named),
        };
        merged.then_some(kind)
    }

    /// While the file `at` is the one on its path.
    fn effective(&self, at: usize) -> Terms {
        let file = &self.installed[at];
        let before = self.installed[..at].iter();
        let before = before.filter(|other| other.placed.to.eq_ignore_ascii_case(&file.placed.to));
        before.fold(file.when.clone(), |when, other| {
            and(&when, &not(&other.when, self.values))
        })
    }

    /// The files named `name` the mod installs in the folder `dlc`, each with
    /// while what it is there.
    fn named(&self, dlc: &str, name: &str) -> Vec<(String, Terms)> {
        let installed = self.installed.iter().enumerate();
        let named = installed.filter(|(_, file)| {
            in_dlc(&file.placed.to).is_some_and(|(of, rest)| {
                of.eq_ignore_ascii_case(dlc) && file_name(rest).eq_ignore_ascii_case(name)
            })
        });
        let named = named.map(|(at, file)| (file.placed.file.clone(), self.effective(at)));
        named.filter(|(_, when)| !when.is_empty()).collect()
    }

    /// Each way the files named `names` come with `file`, with while what.
    fn ways(
        &self,
        dlc: &str,
        file: &str,
        names: &[String],
        when: &Terms,
    ) -> Result<Vec<(Vec<String>, Terms)>, String> {
        let mut ways = vec![(vec![file.to_owned()], when.clone())];
        for name in names {
            let known = self.named(dlc, name);
            if known.is_empty() {
                return Err(format!("{name} is missing from the mod"));
            }
            let mut next = Vec::new();
            for (members, when) in &ways {
                for (member, also) in &known {
                    let when = and(when, also);
                    if !when.is_empty() {
                        let mut members = members.clone();
                        members.push(member.clone());
                        next.push((members, when));
                    }
                }
            }
            if next.len() > WAYS {
                return Err("it depends on too many combinations of choices".into());
            }
            ways = next;
        }
        Ok(ways)
    }

    fn in_folder(
        &mut self,
        kind: &str,
        dlc: &str,
        name: &str,
        file: &str,
        when: &Terms,
    ) -> Result<(), String> {
        let text = || config::text((self.read)(file).unwrap_or_default());
        let own = format!("{dlc}/{name}");
        let folder = format!("DLC/{dlc}");
        let only = [file.to_owned()];
        match kind {
            "pmu" => {
                let functions = plots::read(&text())?.into_iter();
                let records = functions.map(|(name, _)| format!("BioAutoConditionals.{name}"));
                let records = records.collect();
                self.add(
                    "CookedPCConsole/PlotManager.pcc",
                    Some(dlc),
                    records,
                    &only,
                    when,
                );
            }
            "m3gs" => {
                let number = global_shaders::number(name).unwrap_or_default();
                let target = "CookedPCConsole/GlobalShaderCache-PC-D3D-SM5.bin";
                self.add(
                    target,
                    Some(dlc),
                    vec![format!("GlobalShader-{number}")],
                    &only,
                    when,
                );
            }
            "m3cd" => {
                let mut files: Vec<String> = config::read_delta(&text())?
                    .into_iter()
                    .map(|(file, ..)| file)
                    .collect();
                files.sort_by_key(|file| file.to_lowercase());
                files.dedup_by_key(|file| file.to_lowercase());
                if let Some(other) = files.iter().find(|file| !config::is_known(file)) {
                    return Err(format!("the settings file {other} does not exist"));
                }
                let targets = match self.game {
                    Game::Le1 => vec!["CookedPCConsole/Coalesced_INT.bin".to_owned()],
                    Game::Le2 => {
                        let ini = |file| format!("{folder}/CookedPCConsole/{file}.ini");
                        files.iter().map(ini).collect()
                    }
                    Game::Le3 => vec![format!("{folder}/CookedPCConsole/Default_{dlc}.bin")],
                };
                for target in targets {
                    self.add(&target, Some(dlc), vec![own.clone()], &only, when);
                }
            }
            "m3da" => {
                // One package of the game's may take tables from several.
                let mut packages: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for part in tables::read(&text())? {
                    let from = packages.entry(part.into.to_lowercase()).or_default();
                    if !from
                        .iter()
                        .any(|known| known.eq_ignore_ascii_case(&part.from))
                    {
                        from.push(part.from);
                    }
                }
                for (into, from) in packages {
                    let target = format!("CookedPCConsole/{into}");
                    for (members, when) in self.ways(dlc, file, &from, when)? {
                        self.add(&target, Some(dlc), vec![own.clone()], &members, &when);
                    }
                }
            }
            "m3to" => {
                let target = format!("{folder}/CombinedTextureOverrides.btp");
                let names = textures::packages(&text())?;
                for (members, when) in self.ways(dlc, file, &names, when)? {
                    self.add(&target, Some(dlc), vec![own.clone()], &members, &when);
                }
            }
            "sqm" => {
                let when = self.outfits(dlc, &text(), when)?;
                // The third game's menu finds the images itself.
                let images = [format!("SFXHenchImages_{dlc}.pcc")];
                let ways = self.ways(dlc, file, &images, &when)?.into_iter();
                let mut ways: Vec<_> = ways.collect();
                if self.game == Game::Le3 {
                    let any = ways
                        .into_iter()
                        .fold(never(), |any, (_, when)| or(any, when));
                    ways = vec![(only.to_vec(), any)];
                }
                for (members, when) in ways {
                    for target in self.folder_files(true) {
                        self.add(&target, Some(dlc), vec![own.clone()], &members, &when);
                    }
                }
            }
            _ => {
                for target in self.folder_files(false) {
                    self.add(&target, Some(dlc), vec![own.clone()], &only, when);
                }
            }
        }
        Ok(())
    }

    /// While the mod installs every package of its outfits, of those it has.
    fn outfits(&self, dlc: &str, text: &str, when: &Terms) -> Result<Terms, String> {
        let packages = squad::packages(text)?;
        let known = packages.iter().map(|package| {
            let known = self.named(dlc, &format!("{package}.pcc"));
            // Another DLC, or the game, has what the mod has not.
            let any = known
                .iter()
                .fold(never(), |any, (_, when)| or(any, when.clone()));
            if known.is_empty() { always() } else { any }
        });
        Ok(known.fold(when.clone(), |all, one| and(&all, &one)))
    }

    /// The files of the folder Mod Manager makes that outfits change, or
    /// messages.
    fn folder_files(&self, outfits: bool) -> Vec<String> {
        const LANGUAGES: [&str; 8] = ["INT", "ESN", "DEU", "RUS", "FRA", "ITA", "POL", "JPN"];
        let mut names: Vec<String> = vec!["Mount.dlc".into()];
        let title = if self.game == Game::Le3 {
            FOLDER
        } else {
            "DLC_48955"
        };
        names.extend(LANGUAGES.map(|language| format!("{title}_{language}.tlk")));
        let startup = format!("Startup_{FOLDER}.pcc");
        let (conditions, settings) = (
            format!("Conditionals{FOLDER}.cnd"),
            format!("Default_{FOLDER}.bin"),
        );
        let own: &[&str] = match (self.game, outfits) {
            (Game::Le3, _) => &["BioP_Global.pcc", &conditions, &settings],
            (_, true) => &[
                "BIOEngine.ini",
                "BIOGame.ini",
                "BIOUI.ini",
                &startup,
                "BioP_Global.pcc",
                LAST_MISSION,
                "BioH_SelectGUI.pcc",
                "BioP_Exp1Lvl2.pcc",
                "BioP_Exp1Lvl3.pcc",
                "BioP_Exp1Lvl4.pcc",
                "BioD_ZyaVTL_110Jungle.pcc",
            ],
            (_, false) => &[
                "BIOEngine.ini",
                "BIOGame.ini",
                &startup,
                "BioD_Nor_103Messages.pcc",
            ],
        };
        names.extend(own.iter().map(|&name| name.to_owned()));
        let folder = format!("DLC/{FOLDER}/CookedPCConsole");
        names
            .into_iter()
            .map(|name| format!("{folder}/{name}"))
            .collect()
    }
}
