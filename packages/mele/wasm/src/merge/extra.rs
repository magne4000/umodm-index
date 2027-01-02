//! The DLC folder Mod Manager makes for what the mods of the second and the
//! third game bring to the squad's menu and to the private terminal. Each of
//! its files is made from the start each time, from all that goes into it.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use super::apply::Target;
use super::config::{self, Action, Config};
use super::package::{Game, Package, put};
use super::port::loaded;
use super::squad::{self, Outfit};
use super::types::{Said, Types};
use super::{emails, transform::stem};
use crate::mount;

pub const FOLDER: &str = "DLC_MOD_M3_MERGE";

/// Where umodm puts the files of Mod Manager's own that go into the second
/// game's (the `le2_merge_files` hook).
const OWN: &str = "game:Game/ME2/ME3TweaksCore/";
/// The numbers from which Mod Manager gives conditions and transitions.
const CONDITION: i32 = 10000;
const TRANSITION: i32 = 90000;

/// A DLC folder made here, as the games are told of it.
pub struct Folder {
    pub name: &'static str,
    /// Its number, by which the second game calls it.
    pub module: i32,
    /// Its place among the DLC.
    pub priority: i32,
    pub title: &'static str,
    /// The number of its title among the game's texts.
    pub title_id: i32,
}

/// Mod Manager's, past any mod's. The mount file holds the low half of its priority.
const MERGES: Folder = Folder {
    name: FOLDER,
    module: 48955,
    priority: 1_900_000_000 & 0xFFFF,
    title: "ME3TweaksCore Merge DLC",
    title_id: 1_928_304_430,
};

/// One file a mod brings: its bytes, the DLC folder it is for, and the
/// images with it.
pub struct Manifest {
    pub dlc: String,
    pub text: String,
    pub images: Option<Vec<u8>>,
}

/// What the file is made of.
pub struct Parts {
    pub game: Game,
    /// The last DLC's first, as Mod Manager numbers them.
    pub outfits: Vec<Manifest>,
    pub emails: Vec<Manifest>,
    /// The game's files, by their paths, in lower case.
    pub inputs: HashMap<String, Vec<u8>>,
}

/// Whether the game loads the file at `path` before the others: a class is looked
/// for there.
pub fn is_below(game: Game, path: &str) -> bool {
    let inside = path.to_lowercase();
    let file = inside
        .split_once("/cookedpcconsole/")
        .filter(|(folder, _)| !folder.contains("/dlc/"));
    file.is_some_and(|(_, file)| {
        let mut names = loaded(game).iter();
        names.any(|name| {
            file.strip_suffix(".pcc")
                .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
        })
    })
}

/// The bytes of the file `name`, and what was read of the packages below; none for
/// all of it.
pub fn file(name: &str, parts: Parts) -> Result<(Vec<u8>, Option<Said>), String> {
    let mut said = Some(Said::default());
    let made = make(name, parts, &mut said)?;
    Ok((made, said))
}

fn make(name: &str, parts: Parts, said: &mut Option<Said>) -> Result<Vec<u8>, String> {
    let game = parts.game;
    let lower = name.to_ascii_lowercase();
    if lower == "mount.dlc" {
        return Ok(MERGES.mount(game));
    }
    if let Some(name) = lower.strip_suffix(".tlk") {
        return Ok(MERGES.titles(game, name.rsplit('_').next().unwrap_or_default()));
    }
    let images = parts.outfits.iter().filter_map(|manifest| {
        let bytes = manifest.images.as_ref()?;
        let name = format!("SFXHenchImages_{}", manifest.dlc);
        Some(Package::read(&name, bytes.clone().into()).map(|p| (manifest.dlc.clone(), p)))
    });
    let images: BTreeMap<String, Package> = images.collect::<Result<_, String>>()?;
    let first = CONDITION + parts.emails_there();
    let files = parts.outfits.iter().map(|manifest| {
        (
            manifest.text.clone(),
            &*manifest.dlc,
            images.get(&manifest.dlc),
        )
    });
    let outfits = squad::outfits(game, &files.collect::<Vec<_>>(), first)?;
    let made = match (game, &*lower) {
        (_, "biop_global.pcc") => parts.streams(name, &outfits, false),
        (Game::Le3, _) if lower.ends_with(".cnd") => {
            squad::conditions(&parts.highest("BioP_Global.pcc")?, &outfits)
        }
        (Game::Le3, _) if lower.ends_with(".bin") => parts.settings(&outfits),
        (Game::Le2, "bioengine.ini") => {
            let own = [
                format!("+DLCStartupPackage=Startup_{FOLDER}"),
                format!("+Package=PlotManager{FOLDER}"),
                format!("+Package=PlotManagerAuto{FOLDER}"),
            ];
            Ok(MERGES.engine(&own).into_bytes())
        }
        (Game::Le2, "biogame.ini") => Ok(format!(
            "[SFXGame.BioWorldInfo]\r\n\
             +ConditionalClasses=PlotManager{FOLDER}.BioAutoConditionals\r\n"
        )
        .into_bytes()),
        (Game::Le2, "bioui.ini") => {
            let mut text = "[SFXGame.BioSFHandler_PartySelection]\r\n".to_owned();
            for line in squad::menu_second(&outfits) {
                text.push_str(&format!("+lstAppearances={line}\r\n"));
            }
            Ok(text.into_bytes())
        }
        (Game::Le2, _) if lower.starts_with("startup_") => {
            // Its conditions are scripts.
            *said = None;
            parts.startup(&outfits)
        }
        (Game::Le2, "biod_nor_103messages.pcc") => parts.terminal(name, said),
        (Game::Le2, _) if name.eq_ignore_ascii_case(squad::LAST_MISSION) => {
            parts.streams(name, &outfits, true)
        }
        (Game::Le2, "biod_zyavtl_110jungle.pcc") => {
            let mut package = parts.highest(name)?;
            squad::wait_for_any(&mut package)?;
            package.write()
        }
        (Game::Le2, "bioh_selectgui.pcc")
        | (Game::Le2, "biop_exp1lvl2.pcc" | "biop_exp1lvl3.pcc" | "biop_exp1lvl4.pcc") => {
            let mut package = parts.highest(name)?;
            squad::film(
                &mut package,
                parts.own("TeamSelect.swf")?,
                &outfits,
                &images,
            )?;
            package.write()
        }
        _ => Err("no merge makes it".into()),
    };
    made.map_err(|error| format!("{FOLDER}: {name}: {error}"))
}

impl Parts {
    fn own(&self, name: &str) -> Result<&[u8], String> {
        let path = format!("{OWN}{name}").to_lowercase();
        let found = self.inputs.get(&path).map(Vec::as_slice);
        found.ok_or_else(|| format!("{path} is missing"))
    }

    /// The package the game loads under `name`: the one of the last DLC that
    /// has it, else its own.
    fn highest(&self, name: &str) -> Result<Package, String> {
        let end = format!("/cookedpcconsole/{}", name.to_lowercase());
        let mut best: Option<(i64, &str)> = None;
        for path in self.inputs.keys() {
            let Some(folder) = path.strip_suffix(&end) else {
                continue;
            };
            // Its own files come from the others'.
            if folder.ends_with(&format!("/dlc/{}", FOLDER.to_lowercase())) {
                continue;
            }
            let priority = if folder.contains("/dlc/") {
                let Some(mounts) = self
                    .inputs
                    .get(&format!("{folder}/cookedpcconsole/mount.dlc"))
                else {
                    // The game does not load a folder without one.
                    continue;
                };
                mount::priority(self.mount_game(), mounts)?
            } else {
                -1
            };
            if best.is_none_or(|(known, at)| (known, at) < (priority, path)) {
                best = Some((priority, path));
            }
        }
        let (_, path) = best.ok_or_else(|| format!("{name} is missing from the game"))?;
        Package::read(stem(name), self.inputs[path].clone().into())
    }

    fn mount_game(&self) -> mount::Game {
        match self.game {
            Game::Le1 => mount::Game::Le1,
            Game::Le2 => mount::Game::Le2,
            Game::Le3 => mount::Game::Le3,
        }
    }

    /// How many messages the mods in the game bring.
    fn emails_there(&self) -> i32 {
        let files = self
            .inputs
            .iter()
            .filter(|(path, _)| path.ends_with(".emm"));
        let files =
            files.filter_map(|(_, bytes)| emails::emails(&[config::text(bytes)], 0, 0).ok());
        files.map(|emails| emails.len() as i32).sum()
    }

    fn emails(&self) -> Result<Vec<emails::Email>, String> {
        let texts: Vec<String> = self
            .emails
            .iter()
            .map(|manifest| manifest.text.clone())
            .collect();
        emails::emails(&texts, CONDITION, TRANSITION)
    }

    fn streams(&self, name: &str, outfits: &[Outfit], last: bool) -> Result<Vec<u8>, String> {
        let mut package = self.highest(name)?;
        squad::stream(&mut package, outfits, last)?;
        package.write()
    }

    /// The packages the game loads first, in order.
    fn below(&self) -> Result<Rc<Vec<Package>>, String> {
        let mut below = Vec::new();
        let folder = format!(
            "game:{}/BioGame/CookedPCConsole",
            self.mount_game().folder()
        );
        for name in loaded(self.game) {
            let path = format!("{folder}/{name}.pcc").to_lowercase();
            if let Some(bytes) = self.inputs.get(&path) {
                below.push(Package::read(name, bytes.clone().into())?);
            }
        }
        Ok(Rc::new(below))
    }

    /// The package of conditions and transitions the game loads at its start.
    fn startup(&self, outfits: &[Outfit]) -> Result<Vec<u8>, String> {
        let name = format!("Startup_{FOLDER}");
        let package = Package::read(&name, self.own(&format!("{name}.pcc"))?.to_vec().into())?;
        let mut target = Target::new(package, self.below()?)?;
        let emails = self.emails()?;
        emails::transitions(&mut target.package, &emails)?;
        let mut functions = emails::functions(&emails);
        if !outfits.is_empty() {
            let global = self.highest("BioP_Global.pcc")?;
            let last = self.highest(squad::LAST_MISSION)?;
            functions.extend(squad::functions(&global, &last, outfits)?);
        }
        target.plots(
            &format!("PlotManager{FOLDER}.BioAutoConditionals"),
            &functions,
        )?;
        target.types.check()?;
        target.package.write()
    }

    fn terminal(&self, name: &str, said: &mut Option<Said>) -> Result<Vec<u8>, String> {
        let mut package = self.highest(name)?;
        let templates = "103Message_Templates_LE2";
        let bytes = self.own(&format!("{templates}.pcc"))?;
        let templates = Package::read(templates, bytes.to_vec().into())?;
        let types = Types::over(self.below()?);
        emails::terminal(&mut package, &templates, &types, &self.emails()?)?;
        types.check()?;
        *said = types.said();
        package.write()
    }

    /// The third game's settings of the folder.
    fn settings(&self, outfits: &[Outfit]) -> Result<Vec<u8>, String> {
        let mut settings = MERGES.settings();
        let mut add = |file: &str, section: &str, name: &str, action, text: String| {
            let values = settings.entry(file).sections.entry(section).entry(name);
            values.push(config::Value { action, text });
        };
        let global = self.highest("BioP_Global.pcc")?;
        let mut parts = [config::Section::default(), config::Section::default()];
        let [menu, engine] = &mut parts;
        squad::menu_third(&global, outfits, menu, engine)?;
        for ((file, section), part) in [
            ("BioUI", "sfxgame.sfxguidata_teamselect"),
            ("BioEngine", "sfxgame.sfxengine"),
        ]
        .into_iter()
        .zip(parts)
        {
            for (name, values) in part.iter() {
                for value in values {
                    add(file, section, name, value.action, value.text.clone());
                }
            }
        }
        Ok(config::write_compiled(&settings))
    }
}

impl Folder {
    /// The third game's settings for the folder, which have it load its packages.
    pub fn settings(&self) -> Config {
        let mut settings = Config::default();
        let game = r"..\..\BIOGame\DLC";
        let own = format!(r"{game}\{}", self.name);
        let shared = format!(r"{game}\DLC_Shared");
        // Files a mod's folder has, empty or not.
        for file in [
            "BioUI",
            "BioWeapon",
            "BioEngine",
            "BioDifficulty",
            "BioGame",
            "BioCredits",
            "BioInput",
            "BioAI",
        ] {
            let path = format!(r"..\..\biogame\config\{}.ini", file.to_lowercase());
            settings.entry(file).path = path;
        }
        let mut add = |file: &str, section: &str, name: &str, action, text: String| {
            let values = settings.entry(file).sections.entry(section).entry(name);
            values.push(config::Value { action, text });
        };
        let system = "core.system";
        let (new, plain) = (Action::New, Action::Add);
        let paths = |folder: &str, inner: &[&str]| -> Vec<String> {
            inner
                .iter()
                .map(|inner| format!(r"{folder}\{inner}"))
                .collect()
        };
        add(
            "BioEngine",
            "configuration",
            "basedon",
            plain,
            format!(r"{own}\Config\DefaultEngine.ini"),
        );
        for of in ["DLC_Shared", self.name] {
            let text = format!("SFXGameContent{of}");
            add(
                "BioEngine",
                "unrealed.editorengine",
                "editpackages",
                plain,
                text,
            );
        }
        add(
            "BioEngine",
            system,
            "cookpaths",
            Action::Clear,
            String::new(),
        );
        let trash = ["__Trashcan", "Content", "TestContent"];
        for (name, folder, inner) in [
            ("scriptpaths", &shared, &["Script"][..]),
            ("scriptpaths", &own, &["Script"]),
            (
                "cookpaths",
                &own,
                &["Content", "Script", "ScriptFinalRelease"],
            ),
            ("seekfreepcpaths", &shared, &["CookedPCConsole"]),
            ("seekfreepcpaths", &own, &["CookedPCConsole"]),
            ("paths", &shared, &trash),
            ("paths", &own, &trash),
            ("frscriptpaths", &shared, &["ScriptFinalRelease"]),
            ("frscriptpaths", &own, &["ScriptFinalRelease"]),
        ] {
            for path in paths(folder, inner) {
                add("BioEngine", system, name, plain, path);
            }
        }
        for (file, based) in [
            (
                "BioDifficulty",
                r"DLC_Shared_MP\Config\DefaultDifficulty.ini",
            ),
            ("BioCredits", r"DLC_Shared_MP\Config\DefaultDifficulty.ini"),
            ("BioInput", r"DLC_Shared\Config\DefaultInput.ini"),
        ] {
            add(
                file,
                "configuration",
                "basedon",
                new,
                format!(r"{game}\{based}"),
            );
        }
        settings
    }

    /// What mounts the folder.
    pub fn mount(&self, game: Game) -> Vec<u8> {
        let mut out = Vec::new();
        let mut ints = |ints: &[i32]| ints.iter().for_each(|&int| put(&mut out, int));
        if game == Game::Le3 {
            // It loads in single player.
            ints(&[
                1,
                0x2AD,
                0xCD,
                0x3_006B,
                self.priority,
                0,
                8,
                self.title_id,
                self.title_id,
            ]);
            ints(&[0; 18]);
            return out;
        }
        ints(&[0x2AC, 0xA8, 0x1_006B, self.priority, 0, 0, 0, 0, 0]);
        ints(&[0, 0, 0]);
        let text = |out: &mut Vec<u8>, text: &str| {
            put(out, text.len() as i32 + 1);
            out.extend(text.as_bytes());
            out.push(0);
        };
        put(&mut out, self.title_id);
        text(&mut out, self.name);
        put(&mut out, 0);
        put(&mut out, self.title_id);
        out
    }

    /// The second game's `BIOEngine.ini`, which has the game load the folder, and the
    /// `packages` it starts with.
    pub fn engine(&self, packages: &[String]) -> String {
        let mut lines = vec![
            "[Core.System]".to_owned(),
            "!CookPaths=CLEAR".to_owned(),
            format!(r"+SeekFreePCPaths=..\BIOGame\DLC\{}\CookedPC", self.name),
            String::new(),
            "[Engine.DLCModules]".to_owned(),
            format!("{}={}", self.name, self.module),
            String::new(),
            "[DLCInfo]".to_owned(),
            "Version=0".to_owned(),
            "Flags=0".to_owned(),
            format!("Name={}", self.title_id),
            String::new(),
        ];
        if !packages.is_empty() {
            lines.push("[Engine.StartupPackages]".to_owned());
            lines.extend(packages.iter().cloned());
            lines.push(String::new());
        }
        lines.join("\r\n")
    }

    /// The folder's name in the language `code`, in the format of the two games'
    /// texts.
    pub fn titles(&self, game: Game, code: &str) -> Vec<u8> {
        let locale = match code {
            "esn" => "es-es",
            "deu" => "de-de",
            "rus" => "ru-ru",
            "fra" => "fr-fr",
            "ita" => "it-it",
            "pol" => "pl-pl",
            "jpn" => "jp-jp",
            _ => "en-us",
        };
        let folder = if game == Game::Le3 {
            self.name.to_owned()
        } else {
            format!("DLC_{}", self.module)
        };
        // The last number has a text for each of the two sexes.
        let texts = [self.title, &folder, locale, "Male", "Female"];
        let ids = [0, 1, 2, 3, 3].map(|at| self.title_id + at);
        let units: Vec<Vec<u16>> = texts
            .iter()
            .map(|text| text.encode_utf16().chain([0]).collect())
            .collect();
        let (nodes, codes) = config::tree(&units.concat());

        let mut out = Vec::new();
        let mut data: Vec<u8> = Vec::new();
        let mut bits = 0;
        let mut places = Vec::new();
        for unit in &units {
            places.push(bits);
            for &bit in unit.iter().flat_map(|unit| &codes[unit]) {
                if data.len() * 8 == bits as usize {
                    data.push(0);
                }
                *data.last_mut().expect("a byte was just added") |= u8::from(bit) << (bits % 8);
                bits += 1;
            }
        }
        let head = [
            0x006B_6C54,
            3,
            2,
            4,
            1,
            nodes.len() as i32,
            data.len() as i32,
        ];
        let entries = ids
            .into_iter()
            .zip(places)
            .flat_map(|(id, place)| [id, place]);
        // The first node is the root here.
        let last = nodes.len() as i32 - 1;
        let nodes = nodes.iter().rev().flatten();
        let nodes = nodes.map(|&node| if node < 0 { node } else { last - node });
        head.into_iter()
            .chain(entries)
            .chain(nodes)
            .for_each(|int| put(&mut out, int));
        out.extend(data);
        out
    }
}
