//! The log of Satisfactory with the Satisfactory Mod Loader, as the game with SML 3.12
//! wrote it, and as players posted theirs.

use crate::loaded::{File, Logged, Named, Outcome, Told};

/// What the game says of each mod. It calls one by the name of its `.uplugin`.
pub fn told(log: &str, files: &[File]) -> Told {
    let names = files.iter().map(|file| {
        let name = name(&file.path);
        let name = name.map(|name| Named {
            name: name.to_owned(),
            version: None,
        });
        Vec::from_iter(name)
    });
    Told {
        names: names.collect(),
        ..read(log)
    }
}

/// The mod of a `<mod>/<mod>.uplugin`: none for one that lies elsewhere.
fn name(path: &str) -> Option<&str> {
    let mut parts = path.rsplit('/');
    let (name, _) = parts.next()?.rsplit_once('.')?;
    parts
        .next()
        .is_some_and(|folder| folder.eq_ignore_ascii_case(name))
        .then_some(name)
}

fn failed(name: &str, why: String) -> Logged {
    Logged {
        mod_: Named {
            name: name.to_owned(),
            version: None,
        },
        outcome: Outcome::Failed(why),
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\', ':']).next().unwrap_or(path)
}

fn is_version(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit())
}

/// `LogSatisfactoryModLoader: Display: List of loaded mods:`, then
/// `LogSatisfactoryModLoader: Display: MadeUp: 1.2.0` for each, the game's own
/// module and the loader among them. Before it, the game says why it takes a mod
/// that is broken out, or stops: `LogPluginManager: Error: Failed to load Plugin
/// (<path>/MadeUp.uplugin); <why>` or `Plugin 'MadeUp' failed to load because <why>`,
/// and, where versions do not go together, `Plugin MadeUp requires SML version
/// matching ^3.13.0 (received: 3.12.1)`.
fn read(text: &str) -> Told {
    const ERROR: &str = "LogPluginManager: Error: ";
    const LACKS: &str = " failed to load because ";
    let mut mods = Vec::new();
    let mut complete = false;
    let mut listing = false;
    // What it listed since it began to.
    let mut listed = 0;
    for line in text.lines() {
        // What it could not load it said before.
        if complete {
            break;
        }
        let error = line.split_once(ERROR).map(|(_, error)| error);
        let broken = error.and_then(|error| {
            if let Some(rest) = error.strip_prefix("Failed to load Plugin (") {
                let (file, why) = rest.split_once(".uplugin); ")?;
                return Some((file_name(file), why));
            }
            let (name, why) = error.strip_prefix("Plugin '")?.split_once('\'')?;
            // What to do about it comes after two spaces.
            let why = why.strip_prefix(LACKS)?;
            Some((name, why.split_once("  ").map_or(why, |(why, _)| why)))
        });
        // Each line alone, then again as an error of the log's.
        let wants = line.strip_prefix("Plugin ").and_then(|rest| {
            let (name, why) = rest.split_once(' ')?;
            why.starts_with("requires ").then_some((name, why))
        });
        if let Some((name, why)) = broken.or(wants) {
            mods.push(failed(name, why.to_owned()));
            continue;
        }
        // Code made for another version of the game or the loader.
        let code = line.split_once("Failed to load '").and_then(|(_, rest)| {
            let (path, _) = rest.split_once("' (GetLastError=")?;
            let (folder, _) = path.split_once("/Mods/")?.1.split_once("/Binaries/")?;
            Some((file_name(folder), file_name(path)))
        });
        if let Some((name, file)) = code {
            mods.push(failed(name, format!("the game could not load {file}")));
            continue;
        }
        let said = line.split_once("LogSatisfactoryModLoader: Display: ");
        let Some((_, message)) = said else {
            // Another part of the game speaks.
            complete |= listing && listed > 0;
            listing &= listed == 0;
            continue;
        };
        if message.trim_end() == "List of loaded mods:" {
            (listing, listed) = (true, 0);
        } else if listing
            && let Some((name, version)) = message.split_once(": ")
            && is_version(version)
        {
            mods.push(Logged {
                mod_: Named {
                    name: name.trim().to_owned(),
                    version: Some(version.trim().to_owned()),
                },
                outcome: Outcome::Loaded,
            });
            listed += 1;
        } else {
            complete |= listing && listed > 0;
            listing = false;
        }
    }
    Told {
        mods,
        complete,
        failed_alone: false,
        names: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(told: &Told) -> Vec<&str> {
        let mods = { told.mods.iter() }.filter(|it| matches!(it.outcome, Outcome::Loaded));
        mods.map(|it| &*it.mod_.name).collect()
    }

    fn failures(told: &Told) -> Vec<(&str, &str)> {
        let mods = told.mods.iter();
        mods.filter_map(|it| match &it.outcome {
            Outcome::Failed(why) => Some((&*it.mod_.name, &**why)),
            Outcome::Loaded => None,
        })
        .collect()
    }

    #[test]
    fn sml_lists_the_mods_of_the_game() {
        let log = "\
LogPluginManager: Mounting Mod plugin Lamps
[2026.12.31-23.54.56:075][  0]LogSatisfactoryModLoader: Display: Satisfactory Mod Loader v.3.12.1+867 pre-initializing...
[2026.12.31-23.55.04:853][  0]LogSatisfactoryModLoader: Display: List of loaded mods:
[2026.12.31-23.55.04:856][  0]LogSatisfactoryModLoader: Display: Lamps: 2.1.2
[2026.12.31-23.55.04:856][  0]LogSatisfactoryModLoader: Display: Belts: 0.4.0-beta.1
[2026.12.31-23.55.04:856][  0]LogSatisfactoryModLoader: Display: FactoryGame: 588266.0.0
[2026.12.31-23.55.04:856][  0]LogSatisfactoryModLoader: Display: SML: 3.12.1
[2026.12.31-23.55.05:315][  0]LogStaticMesh: [PowerSnail] Mesh is marked for CPU read.
[2026.12.31-23.55.05:508][  0]LogSatisfactoryModLoader: Discovered 4 game instance modules
[2026.12.31-23.55.05:562][  0]LogSatisfactoryModLoader: Display: Performing mod loader initialization
";
        let read = told(log, &[]);
        assert!(read.complete);
        assert_eq!(loaded(&read), ["Lamps", "Belts", "FactoryGame", "SML"]);
        let features = "game:FactoryGame/Mods/GameFeatures/Lamps/Lamps.uplugin";
        assert_eq!(name(features), Some("Lamps"));
        assert_eq!(name("game:FactoryGame/Mods/Rails/Other.uplugin"), None);

        // The lines of real starts that failed.
        let log = super::read(
            "LogPluginManager: Error: Failed to load Plugin (Z:/Game/FactoryGame/Mods/Belts/\
             Belts.uplugin); Plugin references must have an 'Enabled' field\n\
             [2027.01.01-00.23.06:947][  0]LogPluginManager: Error: Plugin 'Maps' failed to load \
             because module 'Maps' could not be found.  Please ensure the plugin is properly \
             installed.\n\
             [2027.01.01-00.39.51:058][  0]LogWindows: Error: appError called: Fatal error: \
             [File:x] [Line: 214] \n\
             Found mismatched dependencies versions in the environment. Loading cannot continue: \n\
             Plugin Lamps requires SML version matching ^3.13.0 (received: 3.12.1)\n\
             Plugin Doors requires game version >=999999 (current: 588266)\n\
             LogWindows: Failed to load '../../../FactoryGame/Mods/GameFeatures/Rails/Binaries/Win64/\
             FactoryGameSteam-Rails-Win64-Shipping.dll' (GetLastError=317)\n\
             Failed to load 'aqProf.dll' (GetLastError=126)\n\
             [2027.01.01-00.39.59:058][  0]LogWindows: Error: Plugin Lamps requires SML version \
             matching ^3.13.0 (received: 3.12.1)\n",
        );
        assert_eq!(
            failures(&log),
            [
                ("Belts", "Plugin references must have an 'Enabled' field"),
                ("Maps", "module 'Maps' could not be found."),
                (
                    "Lamps",
                    "requires SML version matching ^3.13.0 (received: 3.12.1)"
                ),
                ("Doors", "requires game version >=999999 (current: 588266)"),
                (
                    "Rails",
                    "the game could not load FactoryGameSteam-Rails-Win64-Shipping.dll"
                ),
            ]
        );
        assert!(!log.complete);
    }

    #[test]
    fn sml_says_nothing_of_the_mods_it_did_not_list_yet() {
        let log = "\
[2026.12.31-23.54.56:075][  0]LogSatisfactoryModLoader: Display: Satisfactory Mod Loader v.3.12.1+867 pre-initializing...
LogPluginManager: Error: Failed to load Plugin (Z:/Game/Mods/Belts/Belts.uplugin); why
[2026.12.31-23.55.04:853][  0]LogSatisfactoryModLoader: Display: List of loaded mods:
[2026.12.31-23.55.04:854][  0]LogCommonUser: Warning: HandleNetworkConnectionStatusChanged
[2026.12.31-23.55.04:856][  0]LogSatisfactoryModLoader: Display: Lamps: 2.1.2
[2026.12.31-23.55.05:315][  0]LogStaticMesh: [PowerSnail] Mesh is marked for CPU read.
";
        assert_eq!(loaded(&read(log)), ["Lamps"]);
        assert!(read(log).complete);
        // The game stopped before it listed them, or goes on.
        let (before, _) = log.split_once("[2026.12.31-23.55.04:853]").unwrap();
        assert!(!read(before).complete);
        let (listing, _) = log.split_once("[2026.12.31-23.55.05:315]").unwrap();
        assert!(!read(listing).complete);
    }
}
