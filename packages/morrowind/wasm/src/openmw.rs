//! OpenMW's log, by `contentloader.cpp` of OpenMW/openmw, and by what it wrote with the
//! game.

use crate::loaded::{File, Logged, Outcome, Told};
use crate::{failed, named};

/// What OpenMW says of each mod. It calls one by its plugin.
pub fn told(log: &str, files: &[File]) -> Told {
    let names = files.iter().map(|file| {
        let name = file.path.rsplit('/').next().unwrap_or_default();
        vec![named(name)]
    });
    Told {
        names: names.collect(),
        ..read(log)
    }
}

/// `[12:43:09.310 I] Loading content file Lamps.esp`, one after the other, and then
/// what it does once it has them all. One that it cannot load stops it:
/// `[12:43:09.310 E] Fatal error: Failed loading Lamps.esp: ...`.
fn read(text: &str) -> Told {
    let mut mods = Vec::new();
    let mut complete = false;
    let mut reading = false;
    for line in text.lines() {
        let Some((_, said)) = line
            .strip_prefix('[')
            .and_then(|line| line.split_once("] "))
        else {
            continue;
        };
        if let Some(file) = said.strip_prefix("Loading content file ") {
            reading = true;
            mods.push(Logged {
                mod_: named(file),
                outcome: Outcome::Loaded,
            });
        } else if let Some(why) = said.strip_prefix("Fatal error: ") {
            let stopped = why
                .strip_prefix("Failed loading ")
                .and_then(|rest| rest.split_once(": "));
            if let Some((file, reason)) = stopped {
                mods.push(failed(file, reason));
            }
            break;
        } else if reading && said.contains("navmesh.db") {
            complete = true;
            break;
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

    #[test]
    fn openmw_says_which_plugins_it_read() {
        // What 0.52.0 wrote with the French Morrowind.
        let start = "[12:43:09.018 I] Adding BSA archive /games/Morrowind/Data Files/Bloodmoon.bsa\n\
                     [12:43:09.090 I] Loading content file Morrowind.esm\n\
                     [12:43:09.310 I] Loading content file Clean Granny Claus' Christmas Gifts.esp\n";
        let loaded = |name: &str| Logged {
            mod_: named(name),
            outcome: Outcome::Loaded,
        };
        let read_ = [
            loaded("Morrowind.esm"),
            loaded("Clean Granny Claus' Christmas Gifts.esp"),
        ];
        let reading = read(start);
        assert_eq!(reading.mods, read_);
        assert!(!reading.complete);
        let done = "[12:43:25.269 I] Using /home/a/.local/share/openmw/navmesh.db to store \
                    navigation mesh cache\n";
        let log = read(&format!("{start}{done}"));
        assert_eq!(log.mods, read_);
        assert!(log.complete);
        let stopped = "[12:43:09.311 E] Fatal error: Failed loading Lamps.esp: the content file \
                       does not exist\n";
        let log = read(&format!("{start}{stopped}"));
        let why = "the content file does not exist";
        assert_eq!(log.mods.last(), Some(&failed("Lamps.esp", why)));
        assert!(!log.complete);
    }
}
