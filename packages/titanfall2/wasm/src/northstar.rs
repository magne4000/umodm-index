//! Northstar's log, by `modmanager.cpp` and `mod.cpp` of R2Northstar/NorthstarLauncher.

use crate::loaded::{File, Logged, Named, Outcome, Told};

/// What Northstar says of each mod. A mod is a folder there, whatever name it says it
/// has.
pub fn told(log: &str, files: &[File]) -> Told {
    let names = files.iter().map(|file| {
        let folder = file.path.rsplit(['/', ':']).nth(1);
        Vec::from_iter(folder.map(named))
    });
    Told {
        names: names.collect(),
        ..read(log)
    }
}

fn named(name: &str) -> Named {
    Named {
        name: name.to_owned(),
        version: None,
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\', ':']).next().unwrap_or(path)
}

/// `[2026-12-31] [05:00:00] [NORTHSTAR] [info] Loading mod file at path
/// 'northstar\mods\Lamps'`, then `'Bright Lamps' loaded successfully, version 1.2.0`,
/// with ` (DISABLED)` for one the player turned off, or why it did not.
fn read(text: &str) -> Told {
    let mut complete = false;
    // The last word on a mod counts: it reads them all again when the player asks.
    // Each is a folder, and has the name its file says, which another may have too.
    let mut mods: Vec<(&str, &str, Outcome)> = Vec::new();
    let mut folder = "";
    let mut why = String::new();
    for line in text.lines() {
        let Some((_, message)) = line
            .split_once("] [NORTHSTAR] [")
            .and_then(|(_, rest)| rest.split_once("] "))
        else {
            continue;
        };
        let mut say = |name, outcome| {
            mods.retain(|(own, ..)| *own != folder);
            mods.push((folder, name, outcome));
        };
        if let Some(path) = message.strip_prefix("Loading mod file at path '") {
            folder = file_name(path.trim_end_matches('\''));
            why.clear();
        } else if let Some((name, version)) = message
            .strip_prefix('\'')
            .and_then(|rest| rest.rsplit_once("' loaded successfully, version "))
        {
            say(
                name,
                match version.ends_with(" (DISABLED)") {
                    true => Outcome::Failed("it is turned off in Northstar's Mods menu".into()),
                    false => Outcome::Loaded,
                },
            );
        } else if let Some((_, reason)) = message
            .strip_prefix("Failed reading mod file ")
            .and_then(|rest| rest.split_once("mod.json: "))
        {
            reason.clone_into(&mut why);
        } else if message.starts_with("Skipping blacklisted mod ") {
            "Northstar does not allow this mod".clone_into(&mut why);
        } else if message.starts_with("Mod file at '") && message.ends_with("' failed to load") {
            say("", Outcome::Failed(std::mem::take(&mut why)));
        } else if let Some(name) = message.strip_prefix("Mod '").and_then(|rest| {
            rest.strip_suffix("' has several versions enabled, disabling them all.")
        }) {
            for (_, _, outcome) in mods.iter_mut().filter(|(_, own, _)| *own == name) {
                *outcome = Outcome::Failed(format!("several mods are named {name}"));
            }
        } else if message.starts_with("Using manifesto version ") {
            complete = true;
        }
    }
    // A player may post a part of it, without the path of the first.
    let mods = mods.into_iter().filter(|(folder, ..)| !folder.is_empty());
    let mods = mods.map(|(folder, _, outcome)| Logged {
        mod_: named(folder),
        outcome,
    });
    Told {
        mods: mods.collect(),
        complete,
        failed_alone: false,
        names: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn northstar_says_of_each_folder_what_became_of_it() {
        let line = |level: &str, text: &str| {
            format!("[2026-12-31] [05:00:00] [NORTHSTAR] [{level}] {text}\r\n")
        };
        let reads = |folder: &str, name: &str| {
            line(
                "info",
                &format!(r"Loading mod file at path 'northstar\mods\{folder}'"),
            ) + &line("info", &format!("Loading mod '{name}'"))
        };
        let loaded = |folder: &str, name: &str, off: &str| {
            reads(folder, name)
                + &line("info", &format!("'{name}' contains Script 'lamps.nut'"))
                + &line(
                    "info",
                    &format!("'{name}' loaded successfully, version 1.2.0{off}"),
                )
        };
        let failed = |folder: &str| {
            let file = format!(r"northstar\mods\{folder}\mod.json");
            line("warning", &format!("Mod file at '{file}' failed to load"))
        };
        let text = [
            loaded("Bob-Lamps", "Bob's Lamps", ""),
            loaded("Bob-Off", "Off", " (DISABLED)"),
            loaded("Bob-Red", "Lasso", ""),
            loaded("Bob-Pink", "Lasso", ""),
            line("info", r"Loading mod file at path 'northstar\mods\Bob-Bad'"),
            line(
                "error",
                "Failed reading mod file northstar\\mods\\Bob-Bad\\mod.json: encountered parse \
                 error \"Invalid value.\" at offset 12",
            ),
            failed("Bob-Bad"),
            reads("Bob-Old", "Mod Settings"),
            line("warning", "Skipping blacklisted mod \"Mod Settings\"!"),
            failed("Bob-Old"),
        ]
        .concat();
        let of = |log: &Told, folder: &str| {
            let mut mods = log.mods.iter().filter(|own| own.mod_.name == folder);
            mods.next().map(|own| own.outcome.clone())
        };
        let why = |reason: &str| Some(Outcome::Failed(reason.to_owned()));
        let before = read(&text);
        // It is not done with them yet.
        assert!(!before.complete);
        assert_eq!(of(&before, "Bob-Red"), Some(Outcome::Loaded));
        let twice = "Mod 'Lasso' has several versions enabled, disabling them all.";
        let done = line("warning", twice)
            + &line("warning", "\t-> v1.2.0 is now disabled.")
            + &line("info", "Using manifesto version 1 to set mods state.");
        let log = read(&(text + &done));
        assert!(log.complete);
        assert_eq!(of(&log, "Bob-Lamps"), Some(Outcome::Loaded));
        let off = "it is turned off in Northstar's Mods menu";
        assert_eq!(of(&log, "Bob-Off"), why(off));
        assert_eq!(of(&log, "Bob-Red"), why("several mods are named Lasso"));
        assert_eq!(of(&log, "Bob-Pink"), why("several mods are named Lasso"));
        let broken = "encountered parse error \"Invalid value.\" at offset 12";
        assert_eq!(of(&log, "Bob-Bad"), why(broken));
        assert_eq!(
            of(&log, "Bob-Old"),
            why("Northstar does not allow this mod")
        );
        let file = File {
            path: "game:northstar/mods/Bob-Lamps/mod.json".to_owned(),
            bytes: None,
        };
        assert_eq!(told("", &[file]).names[0][0].name, "Bob-Lamps");
    }
}
