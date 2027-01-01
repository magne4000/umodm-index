//! What a mod's `mod.info` says of it, read line by line as the game does
//! (`zombie.gameStates.ChooseGameInfo.readModInfoAux`, 42.23).

use crate::version::Version;

/// The id the game gives a mod whose `mod.info` has none.
const NO_ID: &str = "undefined_id";

#[derive(Debug, Default)]
pub struct Info {
    pub id: String,
    /// Empty when it has none.
    pub name: String,
    /// `modversion`, when it is dotted numbers.
    pub version: Option<String>,
    /// The ids it had before.
    pub renamed_from: Vec<String>,
    pub requires: Vec<String>,
    pub incompatible: Vec<String>,
    pub after: Vec<String>,
    pub before: Vec<String>,
    /// The first and the last version of the game it loads in.
    pub min: Option<Version>,
    pub max: Option<Version>,
    /// The line with a version the game cannot read, for which it leaves the mod
    /// out.
    pub broken: Option<String>,
}

impl Info {
    /// Reads a `mod.info`. `folder` is the id of a mod of build 41 that gives none.
    pub fn read(bytes: &[u8], folder: Option<&str>) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let mut info = Self {
            id: folder.unwrap_or(NO_ID).to_owned(),
            ..Self::default()
        };
        // The game looks for a key anywhere in a line, in this order, and the last
        // line with one counts.
        for line in text.trim_start_matches('\u{feff}').split(['\r', '\n']) {
            let said = |key: &str| line.contains(key).then(|| line.replace(key, ""));
            let starts = |key: &str| line.strip_prefix(key).map(str::trim);
            if let Some(id) = starts("renamedFromId=") {
                info.renamed_from.extend(ids(id));
            } else if let Some(name) = said("name=") {
                if !name.trim().is_empty() {
                    info.name = name.trim().to_owned();
                }
            } else if line.contains("poster=") || line.contains("description=") {
            } else if let Some(list) = said("require=") {
                info.requires = ids(&list);
            } else if let Some(list) = said("incompatible=") {
                info.incompatible = ids(&list);
            } else if let Some(list) = said("loadModAfter=") {
                info.after = ids(&list);
            } else if let Some(list) = said("loadModBefore=") {
                info.before = ids(&list);
            } else if let Some(id) = starts("id=") {
                if !id.is_empty() {
                    info.id = id.replace('\\', "");
                }
            } else if let Some(version) = said("modversion=") {
                info.version = Some(version.trim().to_owned()).filter(|it| is_dotted(it));
            } else if let Some(max) = starts("versionMax=").filter(|max| !max.is_empty()) {
                info.max = Version::parse(max, 999);
                if info.max.is_none() {
                    info.broken = Some(line.trim().to_owned());
                }
            } else if let Some(min) = starts("versionMin=").filter(|min| !min.is_empty()) {
                info.min = Version::parse(min, 0);
                if info.min.is_none() {
                    info.broken = Some(line.trim().to_owned());
                }
            }
        }
        info
    }

    /// What people call it.
    pub fn title(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }

    /// Whether it is in the versions it gives.
    pub fn loads_in(&self, game: Version) -> bool {
        // Build 41 knows no patch, neither of its own version nor of a mod's.
        let known = |version: Version| match game.major {
            ..42 => version.minor_only(),
            _ => version,
        };
        self.min.is_none_or(|min| known(min) <= known(game))
            && self.max.is_none_or(|max| known(max) >= known(game))
    }
}

/// The ids in a list, which many authors write `\First,\Second`.
fn ids(list: &str) -> Vec<String> {
    let ids = list.split(',').map(|id| id.replace('\\', ""));
    let ids = ids.map(|id| id.trim().to_owned());
    ids.filter(|id| !id.is_empty()).collect()
}

fn is_dotted(version: &str) -> bool {
    let number = |part: &str| {
        !part.is_empty() && part.len() < 10 && part.bytes().all(|b| b.is_ascii_digit())
    };
    version.split('.').all(number)
}
