//! The code of the `mele` package: the `moddesc` format, which reads a mod
//! made for ME3Tweaks Mod Manager and its `moddesc.ini`, or bare DLC folders.

use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:mele;

            world mele {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/format@1.0.0;
            }
        ",
        world: "umodm-index:mele/mele",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
    });

    use super::Package;
    export!(Package with_types_in self);
}

mod compile;
mod ini;
pub mod merge;
mod mount;
mod terms;

use bindings::exports::umodm::plugin::format;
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
        if name != "moddesc" {
            return Err(format!("no format named {name}"));
        }
        // The files it needs come whole (`reads`): it asks for no range.
        let paths: Vec<String> = paths.into_iter().map(|file| file.path).collect();
        let read = |wanted: &str| {
            files
                .iter()
                .find(|file| file.path == wanted)
                .map(|file| file.bytes.as_slice())
        };
        let Some(compiled) = compile::compile(&paths, &read)? else {
            log("moddesc: no moddesc.ini, and no DLC folder");
            return Ok(None);
        };
        log(&format!(
            "moddesc: {} options, {} choices, {} notes",
            compiled.options.len(),
            compiled.choices.len(),
            compiled.notes.len()
        ));
        serde_json::to_string(&compiled)
            .map(|json| Some(format::Compiled::Done(json)))
            .map_err(|error| error.to_string())
    }
}
