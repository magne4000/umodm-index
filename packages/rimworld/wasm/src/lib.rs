//! The code of the `rimworld` package: the `about` format, which compiles a
//! mod from its `About.xml`, and the `mods_config` writer, which writes the
//! list of the mods the game loads, `ModsConfig.xml`.

use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:rimworld;

            world rimworld {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/format@1.0.0;
                export umodm:plugin/writer@1.0.0;
            }
        ",
        world: "umodm-index:rimworld/rimworld",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
    });

    use super::Package;
    export!(Package with_types_in self);
}

mod about;
mod compile;
mod config;

use bindings::exports::umodm::plugin::{format, writer};
use bindings::umodm::plugin::log::log;

struct Package;

/// The installation's file that tells the game's version.
const VERSION_FILE: &str = "game:Version.txt";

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
        if name != "about" {
            return Err(format!("no format named {name}"));
        }
        let paths: Vec<&str> = paths.iter().map(|file| file.path.as_str()).collect();
        let bytes = |path: &str| {
            files
                .iter()
                .find(|file| file.path == path)
                .map(|file| file.bytes.as_slice())
        };
        let version = bytes(VERSION_FILE).map(|text| String::from_utf8_lossy(text).into_owned());
        let version = version
            .as_deref()
            .map(|text| text.trim_start_matches('\u{feff}').trim());
        match compile::compile(&paths, &bytes, version)? {
            Some(compiled) => Ok(Some(format::Compiled::Done(compiled.to_string()))),
            None => {
                log("about: no About/About.xml, or an installer umodm reads");
                Ok(None)
            }
        }
    }
}

impl writer::Guest for Package {
    fn render(
        name: String,
        _entries: Vec<String>,
        prior: Option<Vec<u8>>,
        _params: String,
        metadata: String,
    ) -> Result<Vec<u8>, String> {
        log_panics();
        if name != "mods_config" {
            return Err(format!("no writer named {name}"));
        }
        config::render(prior.as_deref(), &metadata)
    }
}
