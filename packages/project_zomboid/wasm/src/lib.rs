//! The code of the `project_zomboid` package: the `mod_info` format, which
//! compiles a mod, or several in one Workshop item, from their `mod.info`.

use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:project-zomboid;

            world project-zomboid {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/format@1.0.0;
                export umodm:plugin/loaded@1.0.0;
            }
        ",
        world: "umodm-index:project-zomboid/project-zomboid",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
    });

    use super::Package;
    export!(Package with_types_in self);
}

mod class;
mod compile;
mod console;
mod info;
mod layout;
mod version;

use bindings::exports::umodm::plugin::{format, loaded};
use bindings::umodm::plugin::log::log;

struct Package;

/// The game's class that holds its version, wherever an installation has it.
const VERSION_CLASS: &str = "zombie/core/Core.class";

/// Sends a panic's message to `log`: on `wasm32-unknown-unknown` a panic
/// traps and its message is lost otherwise (PLUGINS.md §7.5).
fn log_panics() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| std::panic::set_hook(Box::new(|info| log(&info.to_string()))));
}

impl format::Guest for Package {
    fn compile(
        name: String,
        paths: Vec<format::ArtifactFile>,
        files: Vec<format::File>,
        _pieces: Vec<format::Piece>,
    ) -> Result<Option<format::Compiled>, String> {
        log_panics();
        if name != "mod_info" {
            return Err(format!("no format named {name}"));
        }
        let paths: Vec<&str> = paths.iter().map(|file| file.path.as_str()).collect();
        let bytes = |path: &str| {
            let file = files.iter().find(|file| file.path == path);
            file.map(|file| file.bytes.as_slice())
        };
        // The files of the installation come after those of the artifact, in the
        // manifest's order.
        let game = files
            .iter()
            .filter(|file| file.path.starts_with("game:") && file.path.ends_with(VERSION_CLASS))
            .find_map(|file| class::game_version(&file.bytes));
        match compile::compile(&paths, &bytes, game)? {
            Some(compiled) => Ok(Some(format::Compiled::Done(compiled.to_string()))),
            None => {
                log("mod_info: no mod.info, or an installer umodm reads");
                Ok(None)
            }
        }
    }
}

impl loaded::Guest for Package {
    fn read(
        name: String,
        log: String,
        files: Vec<loaded::File>,
    ) -> Result<loaded::Told, String> {
        log_panics();
        if name != "console" {
            return Err(format!("no log named {name}"));
        }
        Ok(console::told(&log, &files))
    }
}
