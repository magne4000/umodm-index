//! tModLoader's log, by `ModLoader.cs`, `ModOrganizer.cs`, `Logging.cs` and
//! `UILoadMods.cs` of tModLoader/tModLoader.

use std::collections::BTreeMap;

use crate::loaded::{File, Logged, Named, Outcome, Told};

/// What tModLoader says of each mod. It calls one as its `.tmod` file is.
pub fn told(log: &str, files: &[File]) -> Told {
    let names = files.iter().map(|file| {
        let name = file.path.rsplit(['/', ':']).next().unwrap_or_default();
        let name = name.rsplit_once('.').map_or(name, |(name, _)| name);
        vec![named(name.to_owned())]
    });
    Told {
        names: names.collect(),
        ..read(log)
    }
}

fn named(name: String) -> Named {
    Named {
        name,
        version: None,
    }
}

/// `[21:14:05.123] [.NET TP Worker/INFO] [tML]: Sandboxing: MadeUp (Made Up) v1.2`,
/// and again for each other thing it does with the mod. The words before the mod
/// are in the game's language.
fn read(text: &str) -> Told {
    let mut complete = false;
    let mut mods: BTreeMap<String, Outcome> = BTreeMap::new();
    let mut loading: Vec<String> = Vec::new();
    // It looks for mods before each load, and once more at the end of it.
    let mut looked = false;
    // Those it turns off, which it does before it says why.
    let mut off: Vec<String> = Vec::new();
    // Those made for another tModLoader, which it tries all the same: the error
    // that follows is of its own code, and tells the player nothing.
    let mut unfit: BTreeMap<&str, &str> = BTreeMap::new();
    for line in text.lines() {
        let Some((head, message)) = line.split_once("] [tML]: ") else {
            continue;
        };
        if let Some(name) = message.strip_prefix("Disabling Mod: ") {
            off.push(name.trim().to_owned());
            continue;
        }
        if head.ends_with("/ERROR") && !off.is_empty() {
            for name in off.drain(..) {
                let reason = unfit.get(&*name).copied().unwrap_or(message);
                mods.insert(name, Outcome::Failed(reason.trim().to_owned()));
            }
            loading.clear();
            continue;
        }
        off.clear();
        if let Some((name, why)) = message
            .strip_prefix("All remaining versions of ")
            .and_then(|rest| rest.split_once(" would be ignored"))
        {
            unfit.extend(why.split_once("Reason: ").map(|(_, reason)| (name, reason)));
        } else if message == "Finding Mods..." {
            looked = true;
        } else if message.starts_with("Mod Load Completed in ") {
            complete = true;
            let loaded = loading.drain(..).map(|name| (name, Outcome::Loaded));
            mods.extend(loaded);
        } else if let Some((before, rest)) = message.split_once(" (")
            && let Some((_, version)) = rest.rsplit_once(") v")
            && is_version(version)
            && let Some(name) = before.rsplit([' ', ':', '\u{ff1a}']).next()
            && !name.is_empty()
        {
            if std::mem::take(&mut looked) {
                loading.clear();
            }
            loading.push(name.to_owned());
        }
    }
    for (name, reason) in unfit {
        let failed = || Outcome::Failed(reason.trim().to_owned());
        mods.entry(name.to_owned()).or_insert_with(failed);
    }
    let mods = mods.into_iter().map(|(name, outcome)| Logged {
        mod_: named(name),
        outcome,
    });
    Told {
        mods: mods.collect(),
        complete,
        failed_alone: false,
        names: Vec::new(),
    }
}

fn is_version(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(told: &Told) -> Vec<&str> {
        let mods = { told.mods.iter() }.filter(|it| matches!(it.outcome, Outcome::Loaded));
        mods.map(|it| &*it.mod_.name).collect()
    }

    fn failed(told: &Told) -> Vec<(&str, &str)> {
        let mods = told.mods.iter();
        mods.filter_map(|it| match &it.outcome {
            Outcome::Failed(why) => Some((&*it.mod_.name, &**why)),
            Outcome::Loaded => None,
        })
        .collect()
    }

    #[test]
    fn tmodloader_names_each_mod_of_a_load_that_ends() {
        let start = "\
[05:00:00.000] [Main Thread/INFO] [tML]: Starting tModLoader client 1.4.4.9+2024.10.3.0
[05:00:01.000] [.NET TP Worker/INFO] [tML]: Finding Mods...
[05:00:01.100] [.NET TP Worker/INFO] [tML]: Sandboxing: Lamps (Night Lamps) v1.2
[05:00:01.200] [.NET TP Worker/INFO] [tML]: Sandboxing: Maps (Maps) v0.3
[05:00:01.900] [.NET TP Worker/INFO] [tML]: Constructing Mods...
[05:00:02.000] [.NET TP Worker/INFO] [tML]: Adding Content: Lamps (Night Lamps) v1.2
";
        let fails = "\
[05:00:02.500] [.NET TP Worker/INFO] [tML]: Disabling Mod: Maps
[05:00:02.501] [.NET TP Worker/ERROR] [tML]: An error occurred while loading Maps v0.3
The mod has been disabled.
System.NullReferenceException: Object reference not set
";
        let again = "\
[05:00:09.000] [.NET TP Worker/INFO] [tML]: Finding Mods...
[05:00:09.500] [.NET TP Worker/INFO] [tML]: Sandboxing: Lamps (Night Lamps) v1.2
[05:00:09.600] [.NET TP Worker/INFO] [tML]: Adding Content: ModLoader (tModLoader) v2025.6.3.0
[05:00:09.700] [.NET TP Worker/INFO] [tML]: Finalizing Content: Lamps (Night Lamps) v1.2
[05:00:09.800] [.NET TP Worker/INFO] [tML]: Adding Recipes...
[05:00:09.900] [.NET TP Worker/INFO] [tML]: Finding Mods...
[05:00:10.000] [.NET TP Worker/INFO] [tML]: Mod Load Completed in 1000ms
[05:00:30.000] [Main Thread/INFO] [tML]: Disabling Mod: Lamps
[05:00:31.000] [Main Thread/INFO] [tML]: Unloading mods
";
        let reason = "An error occurred while loading Maps v0.3";
        let log = read(&format!("{start}{fails}"));
        assert_eq!(
            (loaded(&log), failed(&log)),
            (vec![], vec![("Maps", reason)])
        );
        assert!(!log.complete);
        let log = read(&format!("{start}{fails}{again}"));
        assert!(log.complete);
        assert_eq!(
            (loaded(&log), failed(&log)),
            (vec!["Lamps", "ModLoader"], vec![("Maps", reason)])
        );
        // Made for an older tModLoader, which says so before it fails on one.
        let old = "\
[05:00:00.900] [.NET TP Worker/WARN] [tML]: All remaining versions of Maps would be ignored, \
continuing anyway so that at least one can be shown. Reason: mod is for a different release
[05:00:00.950] [.NET TP Worker/WARN] [tML]: All remaining versions of Bells would be ignored, \
continuing anyway so that at least one can be shown. Reason: mod is for a different release
";
        let log = read(&format!("{old}{start}{fails}"));
        let reason = "mod is for a different release";
        assert_eq!(failed(&log), [("Bells", reason), ("Maps", reason)]);
        let lamps = File {
            path: "userdata:Mods/Lamps.tmod".to_owned(),
            bytes: None,
        };
        assert_eq!(told("", &[lamps]).names[0][0].name, "Lamps");
    }
}
