//! The settings of Expanded Galaxy Mod, which its author gives a program of their own, EGM
//! Settings. Each is a choice of the mod here, and umodm writes the two files that program
//! does. The settings are data, `data/egm-settings.json`.
//!
//! The game runs `EGMSettings.ini` as commands, one line for each setting, when the number
//! in `EGMSettingsVersion.ini` is higher than the one the save has. The time umodm makes
//! that file is such a number.

use std::sync::LazyLock;

use serde::{Deserialize, Deserializer};

use crate::compile::{By, Choice, Value};
use crate::merges::{Merge, Order};
use crate::terms::{Terms, and, is, never, or};

/// The mod's folder.
pub const DLC: &str = "DLC_MOD_EGM";

/// Where the game looks for the files to run.
const FOLDER: &str = "game:Game/ME3/Binaries";
const SETTINGS: &str = "EGMSettings.ini";
const VERSION: &str = "EGMSettingsVersion.ini";

/// What a line starts with, to set the value of a plot.
const COMMAND: &str = "InitPlotManagerValueByIndex";

/// The plot of the number the game compares with the save's.
const VERSION_PLOT: u32 = 29402;

#[derive(Deserialize)]
struct Table {
    /// The pages of the program, each with its settings as a player reads them.
    pages: Vec<Page>,
    /// The settings, in the order of their lines.
    settings: Vec<Setting>,
}

#[derive(Deserialize)]
struct Page {
    name: String,
    settings: Vec<String>,
}

#[derive(Deserialize)]
struct Setting {
    id: String,
    name: String,
    #[serde(default)]
    about: String,
    plot: u32,
    #[serde(rename = "type")]
    kind: Kind,
    /// The number of the first value; each other has the next one.
    #[serde(default)]
    first: usize,
    default: String,
    /// All it takes to matter.
    #[serde(default)]
    needs: Vec<Need>,
    values: Vec<Known>,
}

/// A plot may have a number and a yes or no, which are two things.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Bool,
    Int,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Int => "int",
        }
    }
}

enum Need {
    /// Parts of the mod the player picks.
    Normandy,
    GalacticWar,
    Squadmates,
    /// Another DLC folder.
    Dlc(String),
}

impl<'de> Deserialize<'de> for Need {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let name = String::deserialize(from)?;
        Ok(match &*name {
            "normandy" => Self::Normandy,
            "galactic-war" => Self::GalacticWar,
            "squadmates" => Self::Squadmates,
            _ => Self::Dlc(name),
        })
    }
}

#[derive(Deserialize)]
struct Known {
    id: String,
    name: String,
    /// The DLC folder that makes it the default.
    with: Option<String>,
}

static TABLE: LazyLock<Table> = LazyLock::new(|| {
    let text = include_str!("../data/egm-settings.json");
    serde_json::from_str(text).expect("the package's own settings are well formed")
});

impl Setting {
    /// The line that gives it its value at `at`, without the command.
    fn record(&self, at: usize) -> String {
        format!("{} {} {}", self.plot, self.kind.name(), self.first + at)
    }
}

/// `text` without its sentences about the program, which umodm does the work of.
pub fn without_the_program(text: &str) -> String {
    let sentences = text.split_inclusive(". ");
    let others = sentences.filter(|sentence| !sentence.contains("EGM Settings"));
    others.collect::<String>().trim_end().to_owned()
}

/// While one of `options`, each a name and while what it is picked, has `name` in its own.
fn picked(options: &[(String, Terms)], name: &str) -> Terms {
    let named = options.iter().filter(|(own, _)| own.contains(name));
    named.fold(never(), |all, (_, when)| or(all, when.clone()))
}

/// The settings as choices of the mod, with the merges that write them. `options`: its own,
/// each with its name and while what it is picked; `member`: a file it always installs;
/// `present`: while what another DLC folder is there.
pub fn settings(
    options: &[(String, Terms)],
    member: &str,
    present: &mut dyn FnMut(&str) -> Terms,
) -> (Vec<Choice>, Vec<Merge>) {
    let mut choices = Vec::new();
    let mut merges = Vec::new();
    for page in &TABLE.pages {
        for id in &page.settings {
            let setting = TABLE.settings.iter().find(|setting| setting.id == *id);
            let setting = setting.expect("a page names settings there are");
            let when = setting.needs.iter().fold(None, |all: Option<Terms>, need| {
                let need = match need {
                    Need::Normandy => picked(options, "Normandy Overhaul"),
                    Need::GalacticWar => picked(options, "Galactic War"),
                    Need::Squadmates => picked(options, "Squadmate Pack (Full)"),
                    Need::Dlc(dlc) => present(dlc),
                };
                Some(all.map_or_else(|| need.clone(), |all| and(&all, &need)))
            });
            if when.as_ref().is_some_and(Vec::is_empty) {
                continue;
            }
            let id = format!("settings-{}", setting.id);
            for (at, value) in setting.values.iter().enumerate() {
                let record = setting.record(at);
                for file in [SETTINGS, VERSION] {
                    merges.push(Merge {
                        target: format!("{FOLDER}/{file}"),
                        records: vec![record.clone()],
                        members: vec![member.to_owned()],
                        parts: Vec::new(),
                        optional: false,
                        always: false,
                        when: Some(is(&id, &value.id)),
                        order: Order {
                            plane: "le3_dlc".into(),
                            entry: Some(DLC.into()),
                        },
                    });
                }
            }
            let mut about = setting.about.clone();
            if choices.is_empty() {
                about += " These settings take effect the next time the Normandy loads.";
            }
            let values = setting.values.iter().map(|value| Value {
                id: value.id.clone(),
                name: value.name.clone(),
                default_when: value.with.as_deref().map(&mut *present),
                by: By::Player,
                ..Value::default()
            });
            choices.push(Choice {
                name: setting.name.clone(),
                about,
                page: page.name.clone(),
                default: Some(setting.default.clone()),
                when,
                values: values.collect(),
                id,
                ..Choice::default()
            });
        }
    }
    (choices, merges)
}

/// A line that sets a plot.
#[derive(Clone, Copy)]
struct Line<'a> {
    plot: u32,
    kind: Kind,
    value: &'a str,
}

impl<'a> Line<'a> {
    /// Reads `<plot> <type> <value>`.
    fn read(record: &'a str) -> Option<Self> {
        let mut words = record.split_ascii_whitespace();
        let (plot, kind, value) = (words.next()?, words.next()?, words.next()?);
        Some(Self {
            plot: plot.parse().ok()?,
            kind: [Kind::Bool, Kind::Int]
                .into_iter()
                .find(|own| own.name().eq_ignore_ascii_case(kind))?,
            value,
        })
    }

    fn is(&self, plot: u32, kind: Kind) -> bool {
        (self.plot, self.kind) == (plot, kind)
    }

    fn text(&self) -> String {
        let Self { plot, kind, value } = self;
        format!("{COMMAND} {plot} {} {value}\r\n", kind.name())
    }
}

/// The fields of a `merge_package` effect that say what to write.
#[derive(Deserialize)]
struct Effect {
    target: String,
    #[serde(default)]
    records: Vec<String>,
}

/// The `transform_params` of the plane the version lies on.
#[derive(Deserialize)]
struct Params {
    /// When the file is made, in minutes since 1970.
    made_at: u64,
}

/// What `effects`, all on one file, make of it when it is one of the mod's two; none for any
/// other.
pub fn apply(
    effects: &[String],
    prior: Option<&[u8]>,
    params: &str,
) -> Result<Option<Vec<u8>>, String> {
    let read = |effect: &String| serde_json::from_str::<Effect>(effect);
    let invalid = |error| format!("invalid effect: {error}");
    let Some(first) = effects.first() else {
        return Ok(None);
    };
    let target = read(first).map_err(invalid)?.target;
    let is = |file: &str| target.eq_ignore_ascii_case(&format!("{FOLDER}/{file}"));
    if is(VERSION) {
        let params = serde_json::from_str::<Params>(params);
        let Params { made_at } =
            params.map_err(|error| format!("invalid transform_params: {error}"))?;
        let (plot, kind, value) = (VERSION_PLOT, Kind::Int, &made_at.to_string());
        return Ok(Some(Line { plot, kind, value }.text().into_bytes()));
    }
    if !is(SETTINGS) {
        return Ok(None);
    }
    let effects: Result<Vec<Effect>, _> = effects.iter().map(read).collect();
    let effects = effects.map_err(invalid)?;
    let records = effects.iter().flat_map(|effect| &effect.records);
    let records: Vec<&str> = records.map(String::as_str).collect();
    lines(
        &String::from_utf8_lossy(prior.unwrap_or_default()),
        &records,
    )
    .map(Some)
}

/// The lines of `prior` and of `records`, which come first for what both set. Those of the
/// settings umodm knows are in the order EGM Settings writes them, after any other.
fn lines<'a>(prior: &'a str, records: &[&'a str]) -> Result<Vec<u8>, String> {
    let read = |record: &&'a str| {
        let line = Line::read(record);
        line.ok_or_else(|| format!("{record} is not a setting"))
    };
    let mut set = records.iter().map(read).collect::<Result<Vec<_>, _>>()?;
    let mut out = String::new();
    for line in prior.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let command = line.split_at_checked(COMMAND.len());
        let command = command.filter(|(command, _)| command.eq_ignore_ascii_case(COMMAND));
        let Some(own) = command.and_then(|(_, record)| Line::read(record)) else {
            out += &format!("{line}\r\n");
            continue;
        };
        if set.iter().any(|known| known.is(own.plot, own.kind)) {
            continue;
        }
        if TABLE.settings.iter().any(|it| own.is(it.plot, it.kind)) {
            set.push(own);
        } else {
            out += &own.text();
        }
    }
    for setting in &TABLE.settings {
        let line = set.iter().find(|line| line.is(setting.plot, setting.kind));
        out.extend(line.map(Line::text));
    }
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use serde_json::json;

    use super::*;
    use crate::terms::is_always;

    const DLC: &str = "DLC_MOD_EGM/CookedPCConsole/Mount.dlc";

    /// Every setting, as the mod with `options` on and the DLC folders `there` has it: each
    /// choice by its id, with the value it takes.
    fn taken(options: &[&str], there: &[&str]) -> (BTreeMap<String, String>, Vec<Merge>) {
        let named: Vec<_> = { options.iter() }
            .map(|name| ((*name).to_owned(), crate::terms::always()))
            .collect();
        let (choices, merges) = settings(&named, DLC, &mut |dlc| match there.contains(&dlc) {
            true => crate::terms::always(),
            false => never(),
        });
        let taken = choices.into_iter().map(|choice| {
            assert!(choice.when.as_ref().is_none_or(is_always), "{}", choice.id);
            let mut values = choice.values.iter();
            let by_itself = values.find(|value| value.default_when.as_ref().is_some_and(is_always));
            let value = by_itself.map(|value| value.id.clone());
            (choice.id, value.or(choice.default).unwrap())
        });
        (taken.collect(), merges)
    }

    /// What the merges of `taken` into `file` make of `prior`.
    fn made(
        (taken, merges): &(BTreeMap<String, String>, Vec<Merge>),
        file: &str,
        prior: &str,
    ) -> String {
        let holds = |merge: &&Merge| {
            let mut terms = merge.when.iter().flatten();
            terms.any(|term| term.iter().all(|(id, is)| taken.get(id) == Some(&is[0])))
        };
        let own = merges.iter().filter(|merge| merge.target.ends_with(file));
        let effects: Vec<String> = own
            .filter(holds)
            .map(|merge| json!({ "target": merge.target, "records": merge.records }).to_string())
            .collect();
        let params = r#"{"made_at":30123456}"#;
        let made = apply(&effects, Some(prior.as_bytes()), params).unwrap();
        String::from_utf8(made.unwrap()).unwrap()
    }

    const ALL: [&str; 2] = [
        "Galactic War + Normandy Overhaul + Visitors + Core",
        "Squadmate Pack (Full)",
    ];
    const DLCS: [&str; 3] = [
        "DLC_MOD_EGM_Miranda",
        "DLC_MOD_EGM_Armors",
        "DLC_MOD_EGM_Shipwreck",
    ];

    /// What EGM Settings 3.0.5 wrote for a player who changed four outfits, but for its
    /// line ends, which git would change.
    const WRITTEN: &str = include_str!("../data/written.ini");

    #[test]
    fn a_player_s_answers_give_the_file_of_egm_settings_byte_for_byte() {
        let mut all = taken(&ALL, &DLCS);
        for (id, value) in [
            ("settings-casual-edi", "alliance-leather"),
            ("settings-casual-ashley", "naval-uniform"),
            ("settings-casual-tali", "formal"),
            ("settings-casual-javik", "black-armor"),
        ] {
            let known = all.0.insert(id.into(), value.into());
            assert!(known.is_some_and(|known| known != value), "{id}");
        }
        let written = WRITTEN.replace('\n', "\r\n");
        assert_eq!(written.len(), 1571);
        assert_eq!(made(&all, SETTINGS, ""), written);
        // Over what the program left, and over what umodm did, it is the same.
        let defaults = made(&taken(&ALL, &DLCS), SETTINGS, "");
        assert_eq!(made(&all, SETTINGS, &defaults), written);
        assert_ne!(defaults, written);
        assert_eq!(
            made(&all, VERSION, "anything"),
            "InitPlotManagerValueByIndex 29402 int 30123456\r\n"
        );
    }

    #[test]
    fn a_setting_is_asked_while_what_it_is_for_is_there() {
        let count = |options: &[&str], there: &[&str]| taken(options, there).0.len();
        assert_eq!(
            count(&["Core QoL", "Squadmate Pack (Minimal)"], &DLCS[..2]),
            12
        );
        assert_eq!(count(&["Normandy Overhaul + Core"], &[]), 20);
        assert_eq!(count(&ALL[..1], &[]), 26);
        assert_eq!(count(&ALL, &[]), 36);
        assert_eq!(count(&ALL, &DLCS[1..]), 37);
        assert_eq!(count(&ALL, &DLCS), 38);
        let citadel = |there: &[&str]| taken(&[], there).0["settings-citadel-dlc"].clone();
        assert_eq!(citadel(&[]), "after-the-citadel-coup");
        assert_eq!(citadel(&["DLC_MOD_LECEMF"]), "disabled");
    }

    #[test]
    fn nobody_is_sent_to_the_program() {
        let text = "More outfits for the squad.  Select them in EGM Settings. Needs a patch.";
        let wanted = "More outfits for the squad. Needs a patch.";
        assert_eq!(without_the_program(text), wanted);
    }

    #[test]
    fn lines_of_others_stay() {
        let prior = "initplotmanagervaluebyindex 28857 BOOL 1\n\
                     InitPlotManagerValueByIndex 28857 int 7\n\n  Say hello \n\
                     InitPlotManagerValueByIndex 29339 bool 1";
        let made = lines(prior, &["28993 int 2", "29339 bool 0"]).unwrap();
        assert_eq!(
            String::from_utf8(made).unwrap(),
            "InitPlotManagerValueByIndex 28857 int 7\r\nSay hello\r\n\
             InitPlotManagerValueByIndex 28993 int 2\r\n\
             InitPlotManagerValueByIndex 28857 bool 1\r\n\
             InitPlotManagerValueByIndex 29339 bool 0\r\n"
        );
        let other = json!({ "target": "game:Game/ME3/BioGame/a.ini" }).to_string();
        assert_eq!(apply(&[other], None, "{}"), Ok(None));
    }

    #[test]
    fn the_table_holds_together() {
        let ids: Vec<&str> = TABLE.settings.iter().map(|it| &*it.id).collect();
        let pages = TABLE.pages.iter().flat_map(|page| &page.settings);
        let shown: BTreeSet<&str> = pages.clone().map(String::as_str).collect();
        assert_eq!((pages.count(), shown.len()), (ids.len(), ids.len()));
        assert!(ids.iter().all(|id| shown.contains(id)));
        let plots = TABLE.settings.iter();
        let plots: BTreeSet<_> = plots.map(|it| (it.plot, it.kind.name())).collect();
        assert_eq!(plots.len(), ids.len());
        for setting in &TABLE.settings {
            let values: BTreeSet<&str> = setting.values.iter().map(|it| &*it.id).collect();
            assert_eq!(values.len(), setting.values.len(), "{}", setting.id);
            assert!(values.contains(&*setting.default), "{}", setting.id);
        }
    }
}
