//! The code of the `stardew` package: the `manifest` format, which compiles a
//! mod from the `manifest.json` SMAPI reads in each of its folders.

use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:stardew;

            world stardew {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/format@1.0.0;
                export umodm:plugin/loaded@1.0.0;
            }
        ",
        world: "umodm-index:stardew/stardew",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
        additional_derives: [PartialEq],
    });

    use super::Package;
    export!(Package with_types_in self);
}

mod compile;
mod manifest;
mod smapi;

use bindings::exports::umodm::plugin::{format, loaded};
use bindings::umodm::plugin::log::log;

struct Package;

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
        if name != "manifest" {
            return Err(format!("no format named {name}"));
        }
        let paths: Vec<&str> = paths.iter().map(|file| file.path.as_str()).collect();
        let bytes = |path: &str| {
            files
                .iter()
                .find(|file| file.path == path)
                .map(|file| file.bytes.as_slice())
        };
        match compile::compile(&paths, &bytes)? {
            Some(compiled) => Ok(Some(format::Compiled::Done(compiled.to_string()))),
            None => {
                log("manifest: no manifest.json, or an installer umodm reads");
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
        if name != "smapi" {
            return Err(format!("no log named {name}"));
        }
        Ok(smapi::told(&log, &files))
    }
}
