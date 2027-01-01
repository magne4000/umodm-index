//! Project Zomboid's own log, by its `ZomboidFileSystem`, `GameWindow`, `GameServer` and
//! `DebugLog`, builds 41 and 42.

use crate::info::Info;
use crate::loaded::{File, Logged, Named, Outcome, Told};

/// What the game says of each mod. It calls one by the `id=` of its `mod.info`.
pub fn told(log: &str, files: &[File]) -> Told {
    let names = files.iter().map(|file| {
        let info = Info::read(file.bytes.as_deref().unwrap_or_default(), Some(""));
        Vec::from_iter((!info.id.is_empty()).then(|| named(&info.id)))
    });
    Told {
        names: names.collect(),
        ..read(log)
    }
}

fn named(name: &str) -> Named {
    Named {
        name: name.trim().to_owned(),
        version: None,
    }
}

/// `LOG  : Mod          f:0> loading MadeUp`. Build 41 writes `LOG  : Mod         ,
/// 1669000000000> loading MadeUp`, and its server one more time behind that one:
/// `1669000000000> 104,584> loading MadeUp`.
fn read(text: &str) -> Told {
    let mut complete = false;
    let mut loaded: Vec<&str> = Vec::new();
    let mut missing: Vec<&str> = Vec::new();
    for line in text.lines() {
        let Some((_, said)) = line.split_once(": ") else {
            continue;
        };
        match said.split([' ', ',']).next() {
            Some("Mod") => {
                if let Some((_, id)) = said.split_once("> loading ") {
                    // It loads its mods again for a save with others. One that only
                    // translates is announced before, for a game on a server.
                    if !loaded.contains(&id) && !id.starts_with("translation mod \"") {
                        loaded.push(id);
                    }
                } else if let Some((_, rest)) = said.split_once("> required mod \"")
                    && let Some(id) = rest.strip_suffix("\" not found")
                    && !missing.contains(&id)
                {
                    missing.push(id);
                }
            }
            // What the game does once its mods are loaded, and what a server does.
            Some("General") => {
                complete |= said.ends_with("> Loading Translations")
                    || said.ends_with("> LOADING ASSETS: START");
            }
            _ => {}
        }
    }
    missing.retain(|id| !loaded.iter().any(|own| own.eq_ignore_ascii_case(id)));
    let loaded = loaded.into_iter().map(|id| Logged {
        mod_: named(id),
        outcome: Outcome::Loaded,
    });
    let missing = missing.into_iter().map(|id| Logged {
        mod_: named(id),
        outcome: Outcome::Failed(format!("required mod \"{id}\" not found")),
    });
    Told {
        mods: loaded.chain(missing).collect(),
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

    fn failed(told: &Told) -> Vec<(&str, &str)> {
        let mods = told.mods.iter();
        mods.filter_map(|it| match &it.outcome {
            Outcome::Failed(why) => Some((&*it.mod_.name, &**why)),
            Outcome::Loaded => None,
        })
        .collect()
    }

    #[test]
    fn the_game_names_each_mod_it_loads_and_the_ones_it_lacks() {
        let text = "\
LOG  : General      f:0> Loading Mods\r
WARN : Mod          f:0 at ZomboidFileSystem.loadModAndRequired> required mod \"Shine\" not found\r
WARN : Mod          f:0 at ZomboidFileSystem.loadModAndRequired> required mod \"lamps\" not found\r
LOG  : Mod          f:0> loading Lamps\r
LOG  : Mod          f:0> mod \"Lamps\" overrides media/lua/client/loading x.lua\r
LOG  : Mod          f:0> loading Night Maps\r
";
        let later = "\
LOG  : General      f:0> Loading Translations\r
LOG  : General      f:0> loading 121 zones from map_animals.bin\r
LOG  : Mod          f:0 st:0> loading translation mod \"Lamps\"\r
LOG  : Mod          f:0 st:2,919,714> loading Lamps\r
LOG  : Mod          f:0 st:2,919,714> loading Bells\r
";
        // While it loads them, what is not there may come.
        assert!(!read(text).complete);
        let log = read(&format!("{text}{later}"));
        assert!(log.complete);
        assert_eq!(loaded(&log), ["Lamps", "Night Maps", "Bells"]);
        let reason = "required mod \"Shine\" not found";
        assert_eq!(failed(&log), [("Shine", reason)]);

        let file = |text: &[u8]| File {
            path: "userdata:mods/Lamps/42.13/mod.info".to_owned(),
            bytes: Some(text.to_vec()),
        };
        let files = [
            file(b"\xef\xbb\xbfid=Lamps\r\nname=Night Lamps\r\nrequire=\\Shine\r\n"),
            file(b"name=Other\nid= Other \n"),
            file(b"name=Nothing\nid=\n"),
        ];
        let names = told("", &files).names;
        let names = names.iter().map(|own| own.first().map(|own| &*own.name));
        assert_eq!(
            names.collect::<Vec<_>>(),
            [Some("Lamps"), Some("Other"), None]
        );
    }

    #[test]
    fn build_41_and_its_server_write_another_head() {
        let game = "\
LOG  : General     , 1669000000000> Loading Mods
LOG  : Mod         , 1669000000001> loading Lamps
LOG  : General     , 1669000000002> Loading Translations
";
        let server = "\
WARN : Mod         , 1704191441314> 2,056,845,291> ZomboidFileSystem.loadModAndRequired> required mod \"Shine,Maps\" not found
LOG  : Mod         , 1704191441315> 2,056,845,292> loading Lamps
LOG  : General     , 1704191444264> 2,056,848,241> LOADING ASSETS: START
";
        for text in [game, server] {
            let log = read(text);
            assert!(log.complete, "{text}");
            assert_eq!(loaded(&log), ["Lamps"]);
        }
        let reason = "required mod \"Shine,Maps\" not found";
        assert_eq!(failed(&read(server)), [("Shine,Maps", reason)]);
    }
}
