//! The code of the `morrowind` package: the logs of MWSE, which starts Lua mods in the
//! game's own program, and of OpenMW, another program that plays the game.

use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:morrowind;

            world morrowind {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/loaded@1.0.0;
            }
        ",
        world: "umodm-index:morrowind/morrowind",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
        additional_derives: [PartialEq],
    });

    use super::Package;
    export!(Package with_types_in self);
}

mod mwse;
mod openmw;

use bindings::exports::umodm::plugin::loaded;
use bindings::umodm::plugin::log::log;

struct Package;

/// Sends a panic's message to `log`: on `wasm32-unknown-unknown` a panic
/// traps and its message is lost otherwise (PLUGINS.md §7.5).
fn log_panics() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| std::panic::set_hook(Box::new(|info| log(&info.to_string()))));
}

impl loaded::Guest for Package {
    fn read(name: String, log: String, files: Vec<loaded::File>) -> Result<loaded::Told, String> {
        log_panics();
        match name.as_str() {
            "mwse" => Ok(mwse::told(&log, &files)),
            "openmw" => Ok(openmw::told(&log, &files)),
            _ => Err(format!("no log named {name}")),
        }
    }
}

/// What a log calls a mod; neither says a version.
fn named(name: &str) -> loaded::Named {
    loaded::Named {
        name: name.trim().to_owned(),
        version: None,
    }
}

fn failed(name: &str, why: &str) -> loaded::Logged {
    loaded::Logged {
        mod_: named(name),
        outcome: loaded::Outcome::Failed(why.trim().to_owned()),
    }
}
