//! SMAPI's log, by `LogManager.cs` and `SCore.cs` of Pathoschild/SMAPI, and by
//! `LogParser.cs`, with which <https://smapi.io/log> reads it.

use crate::loaded::{File, Logged, Named, Outcome, Told};
use crate::manifest;

/// What SMAPI says of each mod, and what it calls the mod of each `manifest.json`.
pub fn told(log: &str, files: &[File]) -> Told {
    let names = files.iter().map(|file| {
        let said = manifest::called(file.bytes.as_deref().unwrap_or_default());
        said.map(|(name, version)| Named { name, version })
            .into_iter()
            .collect()
    });
    Told {
        names: names.collect(),
        ..read(log)
    }
}

/// `[21:14:05 INFO  SMAPI]    Made Up 1.2.0 by Somebody | What it does`
fn read(text: &str) -> Told {
    #[derive(PartialEq)]
    enum In {
        Nothing,
        Loaded,
        Skipped,
    }
    let mut log = Told {
        mods: Vec::new(),
        complete: false,
        failed_alone: false,
        names: Vec::new(),
    };
    let mut part = In::Nothing;
    for line in text.lines() {
        let said = line
            .strip_prefix('[')
            .and_then(|line| line.split_once("] "));
        let Some((head, message)) = said else {
            continue;
        };
        if !head.ends_with(" SMAPI") {
            continue;
        }
        let is_list = |what: &str| {
            let count = message
                .strip_prefix("Loaded ")
                .and_then(|m| m.strip_suffix(what));
            count.is_some_and(|count| count.bytes().all(|byte| byte.is_ascii_digit()))
        };
        if is_list(" mods:") || is_list(" content packs:") {
            part = In::Loaded;
        } else if message == "   Skipped mods" {
            part = In::Skipped;
        } else if message == "Mods loaded and ready!" {
            // The rest is what the mods say as the player plays.
            log.complete = true;
            break;
        } else if let Some(entry) = message
            .strip_prefix("      - ")
            .filter(|_| part == In::Skipped)
        {
            let Some((name, reason)) = entry.split_once(" because ") else {
                continue;
            };
            // `(ID: somebody.madeup, path: MadeUp)`, for who asks for it.
            let name = name.split_once(" (ID: ").map_or(name, |(name, _)| name);
            log.mods.push(Logged {
                mod_: with_version(name),
                outcome: Outcome::Failed(reason.to_owned()),
            });
        } else if let Some(entry) = message.strip_prefix("   ").filter(|_| part == In::Loaded) {
            // The name may hold spaces: it ends where a version is followed by
            // the author, the description or nothing.
            let words: Vec<&str> = entry.split(' ').collect();
            let version = (1..words.len()).find(|&at| {
                let next = words.get(at + 1);
                is_version(words[at]) && next.is_none_or(|next| ["by", "|"].contains(next))
            });
            if let Some(at) = version {
                log.mods.push(Logged {
                    mod_: Named {
                        name: words[..at].join(" "),
                        version: Some(words[at].to_owned()),
                    },
                    outcome: Outcome::Loaded,
                });
            }
        } else if !message.trim().is_empty() && !message.starts_with("   ") {
            part = In::Nothing;
        }
    }
    log
}

/// `Some Name 1.2.0`, whose last word is a version.
fn with_version(text: &str) -> Named {
    let (name, version) = match text.trim().rsplit_once(' ') {
        Some((name, version)) if is_version(version) => (name, Some(version.to_owned())),
        _ => (text.trim(), None),
    };
    Named {
        name: name.to_owned(),
        version,
    }
}

fn is_version(text: &str) -> bool {
    let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
    text.starts_with(|c: char| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smapi_lists_what_it_loaded_and_what_it_skipped() {
        let text = "\
[05:00:00 INFO  SMAPI] SMAPI 4.1.10 with Stardew Valley 1.6.15 build 24356 on Microsoft Windows 11
[05:00:00 INFO  SMAPI] Mods go here: C:\\Game\\Mods
[05:00:01 DEBUG SMAPI] Loading mods...
[05:00:02 INFO  SMAPI] Loaded 3 mods:
[05:00:02 INFO  SMAPI]    Content Patcher 2.5.0 by Pathoschild | Loads content packs which edit game data.
[05:00:02 INFO  SMAPI]    Lamps by Night 2 1.2.0 by Nobody
[05:00:02 INFO  SMAPI]    Quiet 1.0.0-beta.2
[05:00:02 INFO  SMAPI] 
[05:00:02 INFO  SMAPI] Loaded 1 content packs:
[05:00:02 INFO  SMAPI]    More Lamps 1.0.0 by Nobody | for Content Patcher | Lamps
[05:00:02 INFO  SMAPI] 
[05:00:02 ERROR SMAPI]    Skipped mods
[05:00:02 ERROR SMAPI]    --------------------------------------------------
[05:00:02 ERROR SMAPI]       These mods could not be added to your game.
[05:00:02 ERROR SMAPI] 
[05:00:02 ERROR SMAPI]       - Maps 0.3.0 because it requires mods which aren't installed (Somebody.Shine).
[05:00:02 ERROR SMAPI]       - Twice (ID: a.b, path: Twice) because you have multiple copies of this mod installed.
[05:00:02 TRACE SMAPI]         (Technical details)
[05:00:02 ERROR SMAPI] 
[05:00:02 INFO  SMAPI]    Patched game code
[05:00:02 INFO  SMAPI]       - Lamps by Night 2
[05:00:03 TRACE Content Patcher] Loaded 9 mods:
[05:00:03 DEBUG SMAPI] Mods loaded and ready!
";
        let log = told(text, &[]);
        assert!(log.complete);
        let mods: Vec<_> = { log.mods.iter() }
            .map(|it| (&*it.mod_.name, it.mod_.version.as_deref(), &it.outcome))
            .collect();
        let why = |text: &str| Outcome::Failed(text.to_owned());
        let needs = why("it requires mods which aren't installed (Somebody.Shine).");
        let twice = why("you have multiple copies of this mod installed.");
        assert_eq!(
            mods,
            [
                ("Content Patcher", Some("2.5.0"), &Outcome::Loaded),
                ("Lamps by Night 2", Some("1.2.0"), &Outcome::Loaded),
                ("Quiet", Some("1.0.0-beta.2"), &Outcome::Loaded),
                ("More Lamps", Some("1.0.0"), &Outcome::Loaded),
                ("Maps", Some("0.3.0"), &needs),
                ("Twice", None, &twice),
            ]
        );
        let file = |text: &[u8]| File {
            path: "game:Mods/Nobody.Lamps/manifest.json".to_owned(),
            bytes: Some(text.to_vec()),
        };
        let lamps =
            b"\xef\xbb\xbf{ // mine\n \"name\": \"Lamps by Night 2\", \"Version\": \"1.2\", }";
        let names = told("", &[file(lamps), file(b"{")]).names;
        let [lamps, broken] = &names[..] else {
            panic!("{names:?}");
        };
        assert_eq!(lamps[0].name, "Lamps by Night 2");
        assert_eq!(lamps[0].version.as_deref(), Some("1.2"));
        assert!(broken.is_empty());
    }
}
