//! The log of MWSE, Morrowind's script extender, by `startLuaMods.lua` of MWSE/MWSE, and
//! by what it wrote with the game.

use crate::loaded::{File, Told};
use crate::{failed, named};

/// What MWSE says of each mod. It calls one by the folder of its script.
pub fn told(log: &str, files: &[File]) -> Told {
    let names = files.iter().map(|file| {
        let script = script(&file.path);
        Vec::from_iter(script.map(|name| named(&name)))
    });
    Told {
        names: names.collect(),
        ..read(log)
    }
}

/// `[LuaManager] ERROR: Failed to run mod initialization script 'Lamps.main':`, with
/// the reason on the next line. It says nothing of a mod it ran without an error, and
/// `MWSE Lua interface initialized.` once it ran them all.
fn read(text: &str) -> Told {
    let mut mods = Vec::new();
    let mut complete = false;
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if let Some(script) = line
            .strip_prefix("[LuaManager] ERROR: Failed to run mod initialization script '")
            .and_then(|rest| rest.split_once("':"))
            .map(|(script, _)| script)
        {
            let key = script.rsplit_once('.').map_or(script, |(key, _)| key);
            mods.push(failed(key, lines.next().unwrap_or_default()));
        } else if line.starts_with("MWSE Lua interface initialized") {
            complete = true;
        }
    }
    Told {
        mods,
        complete,
        failed_alone: true,
        names: Vec::new(),
    }
}

/// What it calls the mod whose script lies at `path`: its folders under `MWSE/mods`,
/// with dots, as `require` has them. `mod_init.lua` is what older ones start with.
fn script(path: &str) -> Option<String> {
    let (folders, file) = path.rsplit_once('/')?;
    let starts = ["main.lua", "mod_init.lua"];
    if !starts.iter().any(|own| file.eq_ignore_ascii_case(own)) {
        return None;
    }
    let folders: Vec<&str> = folders.split(['/', ':']).collect();
    let at = folders.windows(2).position(|pair| {
        pair[0].eq_ignore_ascii_case("mwse") && pair[1].eq_ignore_ascii_case("mods")
    })?;
    let key = folders[at + 2..].join(".");
    (!key.is_empty()).then_some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mwse_names_the_mods_that_failed_alone() {
        // What 2.1.0-5478 wrote with the French Morrowind.
        let start = "Morrowind Script Extender v2.1.0-5478 (built Dec 20 2026) hooked.\r\n\
                     Found MGE XE. Version: 0.19.1.0\r\n";
        let text = format!(
            "{start}[LuaManager] ERROR: Failed to run mod initialization script \
             'bob.lamps.main':\r\nData Files\\MWSE\\mods\\bob\\lamps\\main.lua:3: attempt to index \
             a nil value\r\nMWSE Lua interface initialized.\r\n\
             Fouille rapide mod config registered\r\n"
        );
        let log = read(&text);
        assert!(log.complete && log.failed_alone);
        let why = "Data Files\\MWSE\\mods\\bob\\lamps\\main.lua:3: attempt to index a nil value";
        assert_eq!(log.mods, [failed("bob.lamps", why)]);
        // It stopped before its mods, as it does without the Morrowind Code Patch.
        assert!(!read(start).complete);
        let name = |path: &str| script(&format!("game:Data Files/MWSE/mods/{path}"));
        assert_eq!(name("Bob/Lamps/main.lua").as_deref(), Some("Bob.Lamps"));
        assert_eq!(name("QuickLoot/mod_init.lua").as_deref(), Some("QuickLoot"));
        assert_eq!(name("QuickLoot/config.lua"), None);
    }
}
