//! What a mod merges into files other mods change too: its merge files
//! (`.m3m`), and the files Mod Manager reads in the DLC folders it installs.
//! https://github.com/ME3Tweaks/ME3TweaksModManager/tree/staticfiles/documentation

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::compile::{Bytes, Placed, file_name, in_dlc};
use crate::mems::textures_plane;
use crate::merge::extra::FOLDER;
use crate::merge::squad::{self, LAST_MISSION};
use crate::merge::{config, global_shaders, m3m, package, plots, shared, tables, texts, textures};
use crate::mount::{self, Game};
use crate::terms::{Terms, always, and, is_always, never, not, or};

/// Records of the mod merged into one of the game's files (SPEC §12).
#[derive(Debug, Serialize)]
pub struct Merge {
    pub target: String,
    pub records: Vec<String>,
    pub members: Vec<String>,
    /// What it takes of them, when that is not all.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    /// Whether its plane, one that holds what several mods share, has it all the same.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub always: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<Terms>,
    pub order: Order,
}

/// A range of a member.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Part {
    pub member: String,
    pub offset: u64,
    pub length: u64,
}

/// What ranks a merge among the others of its target (SPEC §7).
#[derive(Debug, PartialEq, Serialize)]
pub struct Order {
    pub plane: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
}

/// The start of a file, which most often holds its manifest or its list.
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
    /// The first bytes of `file`, as many as `end` says by those read so far; none
    /// until they are read.
    fn start(&self, file: &str, end: fn(&[u8]) -> Option<u64>) -> Option<&[u8]> {
        let bytes = (self.read)(file).unwrap_or_default();
        let size = (self.sizes)(file);
        let needed = match end(bytes) {
            Some(needed) => needed.min(size),
            None => START.min(size),
        };
        if (bytes.len() as u64) < needed {
            self.wanted.borrow_mut().push((file.to_owned(), needed));
            return None;
        }
        Some(bytes)
    }
}

/// An option of the mod that turns texts on.
pub struct TextOption {
    /// The folder they are in.
    pub key: String,
    pub name: String,
    pub when: Terms,
}

/// The file that holds all of a mod's texts, packed.
const PACKED_TEXTS: &str = "CombinedTLKMergeData.m3za";

/// A file of texts of the mod.
struct TextFile {
    name: String,
    /// The option that turns it on.
    key: Option<String>,
    /// Its path, or the packed file's and where it lies there.
    member: String,
    range: Option<(u64, u64)>,
}

/// The texts for one package.
struct PackageTexts<'a> {
    package: &'a str,
    tables: Vec<String>,
    files: Vec<&'a TextFile>,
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
            parts: Vec::new(),
            optional: false,
            always: false,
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
            let Some(start) = starts.start(file, m3m::start_size) else {
                continue;
            };
            let manifest = m3m::manifest(start);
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

    /// The texts of the folder `GAME1_EMBEDDED_TLK`, each of its `files` with its path
    /// there: those of a folder in it, while one of `options` turns them on.
    pub fn texts(&mut self, files: &[(&str, &str)], options: &[TextOption], starts: &Starts<'_>) {
        let packed = files
            .iter()
            .find(|(_, rel)| rel.eq_ignore_ascii_case(PACKED_TEXTS));
        let mut list_end = 0;
        let found: Vec<TextFile> = if let Some(&(file, _)) = packed {
            let Some(start) = starts.start(file, texts::list_end) else {
                return;
            };
            list_end = texts::list_end(start).unwrap_or_default();
            let list = match texts::list(start) {
                Ok(list) => list.into_iter(),
                Err(error) => {
                    let name = file_name(file);
                    self.notes
                        .push(format!("{name} was not installed: {error}"));
                    return;
                }
            };
            list.map(|packed| TextFile {
                name: packed.name,
                key: packed.key,
                member: file.to_owned(),
                range: Some((packed.offset, packed.length)),
            })
            .collect()
        } else {
            let loose = files
                .iter()
                .filter(|(_, rel)| rel.to_ascii_lowercase().ends_with(".xml"));
            loose
                .map(|&(file, rel)| TextFile {
                    name: file_name(rel).to_owned(),
                    key: rel
                        .rsplit_once('/')
                        .map(|(folder, _)| file_name(folder).to_owned()),
                    member: file.to_owned(),
                    range: None,
                })
                .collect()
        };
        let unplaced = found
            .iter()
            .filter(|text| texts::place(&text.name).is_none());
        let unplaced: Vec<&str> = unplaced.map(|text| &*text.name).collect();
        if let Some(first) = unplaced.first() {
            let (others, was, name) = match unplaced.len() {
                1 => (String::new(), "was", "the name does"),
                count => (format!(" and {} more", count - 1), "were", "the names do"),
            };
            self.notes.push(format!(
                "{first}{others} {was} not installed: {name} not say which texts of the game to \
                 change"
            ));
        }
        // Of two that change one text, the option's wins, then the later option's.
        let mut turned: Vec<(Option<&str>, Terms)> = vec![(None, always())];
        for option in options {
            let is_its = |key: &str| key.eq_ignore_ascii_case(&option.key);
            if !found
                .iter()
                .any(|text| text.key.as_deref().is_some_and(is_its))
            {
                self.notes.push(format!(
                    "the option {:?} changes no texts: the mod does not have them",
                    option.name
                ));
                continue;
            }
            let mut known = turned.iter_mut();
            match known.find(|(key, _)| key.is_some_and(is_its)) {
                Some((_, when)) => *when = or(std::mem::take(when), option.when.clone()),
                None => turned.push((Some(&option.key), option.when.clone())),
            }
        }
        let copies = self.copies();
        for (key, when) in turned {
            let mut packages: BTreeMap<String, PackageTexts<'_>> = BTreeMap::new();
            for text in &found {
                let on = match (&text.key, key) {
                    (Some(own), Some(key)) => own.eq_ignore_ascii_case(key),
                    (own, key) => own.is_none() && key.is_none(),
                };
                let Some((package, table)) = texts::place(&text.name).filter(|_| on) else {
                    continue;
                };
                let into = packages.entry(package.to_lowercase());
                let into = into.or_insert_with(|| PackageTexts {
                    package,
                    tables: Vec::new(),
                    files: Vec::new(),
                });
                into.tables.push(table.to_owned());
                into.files.push(text);
            }
            for (package, texts) in packages {
                let copies = copies.get(&package).map_or(&[][..], Vec::as_slice);
                self.package_texts(&texts, copies, list_end, &when);
            }
        }
    }

    /// Merges texts into the copy of their package that the game loads, of those the
    /// mod brings, `copies`, else into the game's own.
    fn package_texts(
        &mut self,
        texts: &PackageTexts<'_>,
        copies: &[usize],
        list_end: u64,
        when: &Terms,
    ) {
        let members: BTreeSet<&str> = texts.files.iter().map(|text| &*text.member).collect();
        let members: Vec<String> = members.into_iter().map(str::to_owned).collect();
        let mut parts: Vec<Part> = Vec::new();
        for text in &texts.files {
            let Some((offset, length)) = text.range else {
                continue;
            };
            let part = |offset, length| Part {
                member: text.member.clone(),
                offset,
                length,
            };
            if parts.is_empty() {
                parts.push(part(0, list_end));
            }
            parts.push(part(offset, length));
        }
        let installed = self.installed;
        let mut left = when.clone();
        for &at in copies {
            let Some((_, path)) = installed[at].placed.to.split_once("/BioGame/") else {
                continue;
            };
            let here = self.effective(at);
            let now = and(&left, &here);
            if !now.is_empty() {
                let dlc = in_dlc(&installed[at].placed.to).map(|(dlc, _)| dlc);
                self.add(path, dlc, texts.tables.clone(), &members, &now);
                if let Some(last) = self.out.last_mut() {
                    last.parts.clone_from(&parts);
                }
            }
            left = and(&left, &not(&here, self.values));
        }
        if left.is_empty() {
            return;
        }
        let target = format!("CookedPCConsole/{}.pcc", texts.package);
        self.add(&target, None, texts.tables.clone(), &members, &left);
        if let Some(last) = self.out.last_mut() {
            last.parts = parts;
            // The game may lack the language.
            last.optional = true;
        }
    }

    /// The packages the mod installs in DLC folders, by their names in lower case, the
    /// one of the folder mounted last first: the game loads that one.
    fn copies(&self) -> BTreeMap<String, Vec<usize>> {
        let mut priorities: BTreeMap<String, Option<i64>> = BTreeMap::new();
        let mut copies: BTreeMap<String, Vec<(Option<i64>, usize)>> = BTreeMap::new();
        for (at, file) in self.installed.iter().enumerate() {
            let Some((dlc, rest)) = in_dlc(&file.placed.to) else {
                continue;
            };
            let rest = rest.to_lowercase();
            let Some(name) = rest
                .strip_prefix("cookedpcconsole/")
                .and_then(|rest| file_name(rest).strip_suffix(".pcc"))
            else {
                continue;
            };
            let priority = *{ priorities.entry(dlc.to_lowercase()) }.or_insert_with(|| {
                let mounts = self.installed.iter().find(|other| {
                    in_dlc(&other.placed.to).is_some_and(|(of, rest)| {
                        of.eq_ignore_ascii_case(dlc) && mount::is_mount(rest)
                    })
                })?;
                mount::priority(self.game, (self.read)(&mounts.placed.file)?).ok()
            });
            let known = copies.entry(name.to_owned()).or_default();
            known.push((priority, at));
        }
        let sorted = copies.into_iter().map(|(name, mut all)| {
            all.sort_by_key(|&(priority, _)| Reverse(priority));
            (name, all.into_iter().map(|(_, at)| at).collect())
        });
        sorted.collect()
    }

    fn package_game(&self) -> package::Game {
        self.game.of_package()
    }

    /// Tells the folder of the textures of `.mem` files which `paths` the mod replaces in
    /// a folder of its own, by its `member`: a later mod's are then used. `length`: how
    /// much of it says them, when that is not all.
    fn textures(&mut self, paths: Vec<String>, member: &str, length: Option<u64>, when: &Terms) {
        if paths.is_empty() {
            return;
        }
        let game = self.game.folder();
        let part = |length| Part {
            member: member.to_owned(),
            offset: 0,
            length,
        };
        self.out.push(Merge {
            target: format!(
                "game:{game}/BioGame/DLC/{}/{}",
                shared::FOLDER.name,
                shared::OVERRIDES
            ),
            records: paths,
            members: vec![member.to_owned()],
            parts: length.map(part).into_iter().collect(),
            optional: false,
            always: false,
            when: (!is_always(when)).then(|| when.clone()),
            order: Order {
                plane: textures_plane(self.game).into(),
                entry: None,
            },
        });
    }

    /// The lists of textures the mod ships ready for the loader.
    pub fn lists(&mut self, starts: &Starts<'_>) {
        let installed = self.installed;
        for (at, file) in installed.iter().enumerate() {
            let list = in_dlc(&file.placed.to);
            if !list.is_some_and(|(_, rest)| rest.eq_ignore_ascii_case(shared::OVERRIDES)) {
                continue;
            }
            let member = &file.placed.file;
            let Some(start) = starts.start(member, shared::listed_end) else {
                continue;
            };
            let when = self.effective(at);
            match shared::listed(start) {
                Ok(paths) => self.textures(paths, member, shared::listed_end(start), &when),
                Err(error) => self.notes.push(format!("{}: {error}", file_name(member))),
            }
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
                self.textures(textures::paths(&text())?, file, None, when);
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
