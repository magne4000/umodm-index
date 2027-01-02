//! The log of LE Bink Proxy, which loads the plug-ins (`.asi`) of each game: it names each
//! as it loads it, then again once that one has started.
//! <https://github.com/ME3Tweaks/LEBinkProxy>

use crate::bindings::exports::umodm::plugin::loaded::{File, Logged, Named, Outcome, Told};

/// What the plug-ins' files end with.
const PLUGIN: &str = ".asi";

/// Why one that did not start is not there.
const ENDS: &str = "the log ends while it starts";

/// How far a plug-in came.
struct Plugin<'l> {
    name: &'l str,
    /// Whether it says by itself when it starts.
    waits: bool,
    started: bool,
}

/// What `log` says of the plug-ins of the game that wrote it. `files` are those of every
/// game's: one of another game has no name here.
pub fn told(log: &str, files: &[File]) -> Told {
    let mut plugins: Vec<Plugin> = Vec::new();
    let mut folder = None;
    let mut is_there = false;
    for line in log.lines() {
        // `11:15:43.659  AsiLoaderModule.Activate: loading AutoTOC_LE-v2.asi...`
        let Some((_, line)) = line.trim_end().split_once("  ") else {
            continue;
        };
        let line = line.trim();
        if let Some(exe) = line.strip_prefix("..Initialize: exe path = ") {
            folder = game(exe);
        } else if let Some(name) = line.strip_prefix("AsiLoaderModule.Activate: loading ") {
            plugins.push(Plugin {
                name: name.trim_end_matches('.'),
                waits: false,
                started: false,
            });
        } else if line.starts_with("registerLoadInfo_: all SPI procs were found") {
            if let Some(plugin) = plugins.last_mut() {
                plugin.waits = true;
            }
        } else if line.ends_with("successfully registered the load info.") {
            if let Some(plugin) = plugins.last_mut() {
                plugin.started = !plugin.waits;
            }
        } else if let Some(name) = line.strip_prefix("PostLoad: OnAttach dispatch succeeded [") {
            let name = name.split(']').next().unwrap_or_default();
            let mut all = plugins.iter_mut();
            if let Some(plugin) = all.find(|plugin| plugin.name == name) {
                plugin.started = true;
            }
        }
        // It starts them once it has loaded them all.
        is_there |= line.starts_with("OnAttach: got to preload");
    }
    // The first that did not start is the one the others wait for.
    let stopped = plugins.iter().position(|plugin| !plugin.started);
    let named = |name: &str| Named {
        name: name.to_owned(),
        version: None,
    };
    let started = plugins.iter().filter(|plugin| plugin.started);
    let started = started.map(|plugin| Logged {
        mod_: named(plugin.name),
        outcome: Outcome::Loaded,
    });
    let stopped = stopped.map(|at| Logged {
        mod_: named(plugins[at].name),
        outcome: Outcome::Failed(ENDS.to_owned()),
    });
    let complete = is_there && stopped.is_none();
    let of_this = |file: &File| {
        let name = file.path.rsplit('/').next()?;
        let is_own = folder.is_some() && game(&file.path) == folder;
        (is_own && ends_so(name)).then(|| vec![named(name)])
    };
    Told {
        mods: started.chain(stopped).collect(),
        complete,
        failed_alone: false,
        names: files
            .iter()
            .map(|file| of_this(file).unwrap_or_default())
            .collect(),
    }
}

fn ends_so(name: &str) -> bool {
    let at = name.len().checked_sub(PLUGIN.len());
    at.and_then(|at| name.get(at..))
        .is_some_and(|end| end.eq_ignore_ascii_case(PLUGIN))
}

/// Which of the three games `path` is of: `1` for a file of `Game/ME1`.
fn game(path: &str) -> Option<char> {
    let mut parts = path.split(['/', '\\']);
    parts.find_map(|part| {
        let number = part
            .strip_prefix("ME")
            .or_else(|| part.strip_prefix("me"))?;
        let mut number = number.chars();
        number.next().filter(|_| number.next().is_none())
    })
}
