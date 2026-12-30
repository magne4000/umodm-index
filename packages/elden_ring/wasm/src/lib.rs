//! The code of the `elden_ring` package: the `mod` format, which reads a
//! ModEngine2 mod folder and the param rows its `regulation.bin` changes,
//! and the `param_merge` transform, which merges those rows into the one
//! `regulation.bin` ModEngine2 serves the game.
//!
//! The regulation reader and writer are ported from the `er-params` crate
//! (MIT OR Apache-2.0); `regulation` names the sources of each format fact.

use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:elden-ring;

            world elden-ring {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/format@1.0.0;
                export umodm:plugin/transform@1.0.0;
            }
        ",
        world: "umodm-index:elden-ring/elden-ring",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
    });

    use super::Package;
    export!(Package with_types_in self);
}

#[cfg(test)]
mod fixture;
mod mod_folder;
mod param_merge;
pub mod regulation;

use bindings::exports::umodm::plugin::{format, transform};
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
        // The files it needs come whole (`reads`): it asks for no range.
        let paths: Vec<String> = paths.into_iter().map(|file| file.path).collect();
        if name != "mod" {
            return Err(format!("no format named {name}"));
        }
        if mod_folder::has_installer(&paths) {
            log("mod: a FOMOD installer, which umodm reads");
            return Ok(None);
        }
        let read = |wanted: &str| {
            files
                .iter()
                .find(|file| file.path == wanted)
                .map(|file| file.bytes.as_slice())
        };
        let compiled = mod_folder::compile(&paths, read).map_err(|refusal| refusal.to_string())?;
        let Some(compiled) = compiled else {
            return Ok(None);
        };
        log(&format!(
            "mod: {} files, strip {:?}, {} rows merged, {} notes",
            compiled.files.len(),
            compiled.strip,
            compiled
                .merges
                .iter()
                .map(|m| m.records.len())
                .sum::<usize>(),
            compiled.notes.len()
        ));
        serde_json::to_string(&compiled)
            .map(|json| Some(format::Compiled::Done(json)))
            .map_err(|error| error.to_string())
    }
}

impl transform::Guest for Package {
    fn apply(
        name: String,
        effect: String,
        prior: Option<Vec<u8>>,
        inputs: Vec<transform::Input>,
        _params: String,
    ) -> Result<Vec<u8>, String> {
        log_panics();
        if name != "param_merge" {
            return Err(format!("no transform named {name}"));
        }
        let effect = serde_json::from_str::<param_merge::Effect>(&effect)
            .map_err(|error| format!("bad effect: {error}"))?;
        let inputs: Vec<(&str, &[u8])> = inputs
            .iter()
            .map(|input| (input.name.as_str(), input.bytes.as_slice()))
            .collect();
        let (bytes, rows) = param_merge::apply(&effect, prior.as_deref(), &inputs)?;
        log(&format!("param_merge: {} merges {rows} rows", effect.src));
        Ok(bytes)
    }
}
