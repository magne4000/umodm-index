//! Starbound's log, by `StarRoot.cpp` of OpenStarbound/OpenStarbound, and by the logs of
//! the game's own program, 1.4.4, which writes the same.

use crate::loaded::{File, Logged, Named, Outcome, Told};

/// What the game says of each mod. It calls one by its place in `mods/`.
pub fn told(log: &str, files: &[File]) -> Told {
    let names = files.iter().map(|file| {
        let name = in_mods(&file.path).map(|name| named(name, None));
        Vec::from_iter(name)
    });
    Told {
        names: names.collect(),
        ..read(log)
    }
}

fn named(name: &str, version: Option<&str>) -> Named {
    Named {
        name: name.to_owned(),
        version: version.map(str::to_owned),
    }
}

/// The pack or the folder of `mods/` that `path` is, or is in.
fn in_mods(path: &str) -> Option<&str> {
    let mut parts = path.split(['/', '\\', ':']);
    parts.find(|part| part.eq_ignore_ascii_case("mods"))?;
    parts.next().filter(|name| !name.is_empty())
}

/// `[17:17:59.067] [Info] Root: Detected asset source named 'MadeUp' version '1.2' at
/// '../mods/MadeUp.pak'`, or `Detected unnamed asset source at '...'`, for each mod it
/// loads, and then `Loaded Assets in 2.4 seconds`. Of two with one name it loads one,
/// and says so as it looks for them.
fn read(text: &str) -> Told {
    let mut mods: Vec<Logged> = Vec::new();
    let mut complete = false;
    let mut looked = false;
    for line in text.lines() {
        let Some((_, said)) = line.split_once("] Root: ") else {
            continue;
        };
        if said.starts_with("Scanning for asset sources in directory ") {
            // It looks once more when the player has mods of the Workshop.
            if looked {
                (mods, looked) = (Vec::new(), false);
            }
        } else if let Some(source) = said.strip_prefix("Detected ") {
            looked = true;
            // A mod of the Workshop lies in a folder of Steam's.
            let path = source.rsplit_once(" at '").map(|(_, path)| path);
            let path = path.and_then(|path| path.strip_suffix('\''));
            if let Some(name) = path.and_then(in_mods) {
                mods.push(Logged {
                    mod_: named(name, None),
                    outcome: Outcome::Loaded,
                });
            }
        } else if let Some(twice) = said
            .strip_prefix("Overriding duplicate asset source '")
            .or_else(|| said.strip_prefix("Skipping duplicate asset source '"))
            && let Some((path, rest)) = twice.split_once("' named '")
            && let (Some(name), Some((called, _))) = (in_mods(path), rest.split_once('\''))
        {
            mods.push(Logged {
                mod_: named(name, None),
                outcome: Outcome::Failed(format!(
                    "another mod is also named {called}, and the game loads only one of them"
                )),
            });
        } else if said.starts_with("Loaded Assets in ") {
            complete |= looked;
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
    fn the_last_look_at_the_mods_counts() {
        let first = "\
[17:17:58.637] [Info] Root: Scanning for asset sources in directory '../assets/'
[17:17:58.792] [Info] Root: Scanning for asset sources in directory '../mods/'
[17:17:58.800] [Warn] Root: Overriding duplicate asset source '../mods/Lamps-old.pak' named 'lamps' with higher or equal priority source '../mods/Lamps.pak
[17:17:59.066] [Warn] Root: Unrecognized file in asset directory 'mods_go_here', skipping
[17:17:59.067] [Info] Root: Detected asset source named 'base' at '../assets/packed.pak'
[17:17:59.067] [Info] Root: Detected asset source named 'lamps' version '6.5.2' at '../mods/Lamps.pak'
[17:17:59.067] [Info] Root: Detected unnamed asset source at '..\\mods\\Maps'
[17:17:59.067] [Info] Root: Detected unnamed asset source at '../assets/user'
[17:17:59.067] [Info] Loading assets from: '../assets/packed.pak'
";
        let loads = "[17:18:01.681] [Info] Root: Loaded Assets in 2.4919458529999474 seconds\n";
        let again = "\
[17:18:01.681] [Info] Root: Reloading from disk
[17:18:01.681] [Info] Root: Scanning for asset sources in directory '../assets/'
[17:18:01.825] [Info] Root: Scanning for asset sources in directory '../mods/'
[17:18:02.092] [Info] Root: Scanning for asset sources in directory '/home/a/.local/share/Steam/steamapps/workshop/content/211820/729746228'
[17:18:02.135] [Info] Root: Detected asset source named 'lamps' version '6.5.2' at '../mods/Lamps.pak'
[17:18:02.135] [Info] Root: Detected asset source named 'bells' at '/home/a/.local/share/Steam/steamapps/workshop/content/211820/729746228/contents.pak'
";
        let mods = |told: &Told| -> Vec<(String, bool)> {
            let mods = told.mods.iter();
            mods.map(|it| (it.mod_.name.clone(), it.outcome == Outcome::Loaded))
                .collect()
        };
        let told = read(first);
        assert!(!told.complete);
        let one = |name: &str, loaded| (name.to_owned(), loaded);
        let all = [
            one("Lamps-old.pak", false),
            one("Lamps.pak", true),
            one("Maps", true),
        ];
        assert_eq!(mods(&told), all);
        let told = read(&format!("{first}{loads}"));
        assert!(told.complete);
        assert_eq!(mods(&told), all);
        let told = read(&format!("{first}{loads}{again}{loads}"));
        assert_eq!(mods(&told), [one("Lamps.pak", true)]);
    }

    #[test]
    fn a_mod_is_its_pack_or_its_folder() {
        for (path, name) in [
            ("game:mods/Lamps.pak", Some("Lamps.pak")),
            ("game:openstarbound/mods/Maps/_metadata", Some("Maps")),
            ("game:assets/packed.pak", None),
        ] {
            assert_eq!(in_mods(path), name);
        }
    }
}
