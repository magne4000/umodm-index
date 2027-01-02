//! The logs of two plug-ins of ME3Tweaks that name the folders of mods (`DLC_MOD_…`) they
//! find as the game starts.
//! <https://github.com/ME3Tweaks/LExASIs>

use crate::bindings::exports::umodm::plugin::loaded::{File, Logged, Named, Outcome, Told};

/// LE1 Autoload Enabler, which has the first game load these folders: the game knows none
/// by itself. It names each, and says when it is done.
pub fn autoload(log: &str, files: &[File]) -> Told {
    let found = named_by(log, &["Found DLC Autoload.ini: "]);
    let done = log.contains("All AutoLoaderEnabler tasks completed");
    told(found, done, files, Some('1'))
}

/// LE Texture Override, which has a game find the textures of these folders. It names those
/// that have some: one without is not said to be missing.
pub fn textures(log: &str, files: &[File]) -> Told {
    // `(LE2TextureOverride)`: whose log it is.
    let game = log
        .find("TextureOverride)")
        .and_then(|at| log[..at].chars().next_back());
    let signs = ["Registering DLC mod TFC: ", "loading manifest "];
    told(named_by(log, &signs), false, files, game)
}

/// The folders on the lines of `log` that have one of `signs`, each once.
fn named_by<'l>(log: &'l str, signs: &[&str]) -> Vec<&'l str> {
    let mut found: Vec<&str> = Vec::new();
    for line in log.lines() {
        let paths = signs.iter().filter_map(|sign| line.split_once(sign));
        for name in paths.filter_map(|(_, path)| folder(path)) {
            if !found.iter().any(|own| own.eq_ignore_ascii_case(name)) {
                found.push(name);
            }
        }
    }
    found
}

fn told(found: Vec<&str>, complete: bool, files: &[File], game: Option<char>) -> Told {
    let named = |name: &str| Named {
        name: name.to_ascii_lowercase(),
        version: None,
    };
    let of_game = |path: &str| {
        let mut parts = path.split('/');
        parts.any(|part| {
            part.strip_prefix("ME")
                .is_some_and(|own| own.chars().eq(game))
        })
    };
    let name_of = |file: &File| match of_game(&file.path) {
        true => folder(&file.path).map(named).into_iter().collect(),
        false => Vec::new(),
    };
    Told {
        mods: { found.into_iter() }
            .map(|name| Logged {
                mod_: named(name),
                outcome: Outcome::Loaded,
            })
            .collect(),
        complete,
        failed_alone: false,
        names: files.iter().map(name_of).collect(),
    }
}

/// The folder of a mod that `path` goes through: what follows `DLC`.
fn folder(path: &str) -> Option<&str> {
    let mut parts = path.split(['/', '\\']);
    parts.find(|part| part.eq_ignore_ascii_case("DLC"))?;
    parts.next().filter(|name| !name.is_empty())
}
