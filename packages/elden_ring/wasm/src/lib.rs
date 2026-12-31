//! The code of the `elden_ring` package: the `mod` format, which reads how a
//! mod loads, by its Mod Engine profile or its folders, and the param rows its
//! `regulation.bin` changes, and the `param_merge` transform, which merges those
//! rows into the one `regulation.bin` Mod Engine 3 serves the game.
//!
//! The regulation reader and writer are ported from the `er-params` crate
//! (MIT OR Apache-2.0); `regulation` names the sources of each format fact.

use std::collections::HashSet;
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

mod dll;
#[cfg(test)]
mod fixture;
mod mod_folder;
mod param_merge;
mod profile;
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
        pieces: Vec<format::Piece>,
    ) -> Result<Option<format::Compiled>, String> {
        log_panics();
        if name != "mod" {
            return Err(format!("no format named {name}"));
        }
        let sizes = paths;
        let paths: Vec<String> = sizes.iter().map(|file| file.path.clone()).collect();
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
        // The other files come whole (`reads`); of a DLL, it asks for the few
        // bytes that say what it exports, before any work it would do again.
        let mut pending = Vec::new();
        let mut extensions = HashSet::new();
        for path in mod_folder::dlls(&paths) {
            let size = sizes.iter().find(|file| file.path == path);
            let piece = |(offset, length): dll::Range| {
                let mut pieces = pieces.iter();
                let own = pieces.find(|own| {
                    own.path == path && own.offset == offset && own.bytes.len() as u64 == length
                });
                own.map(|own| own.bytes.as_slice())
            };
            match dll::is_extension(size.map_or(0, |file| file.size), piece) {
                Ok(true) => {
                    extensions.insert(path);
                }
                Ok(false) => {}
                Err((offset, length)) => pending.push(format::Extent {
                    path: path.to_owned(),
                    offset,
                    length,
                }),
            }
        }
        if !pending.is_empty() {
            log(&format!("mod: reading {} ranges of DLLs", pending.len()));
            return Ok(Some(format::Compiled::Need(pending)));
        }
        let compiled = mod_folder::compile(&paths, read, &extensions)
            .map_err(|refusal| refusal.to_string())?;
        let Some(compiled) = compiled else {
            return Ok(None);
        };
        log(&format!(
            "mod: {} files, {} profiles to pick from, strip {:?}, {} rows merged, {} notes",
            compiled.files.len(),
            compiled.options.len(),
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
            .map_err(|error| format!("invalid effect: {error}"))?;
        let inputs: Vec<(&str, &[u8])> = inputs
            .iter()
            .map(|input| (input.name.as_str(), input.bytes.as_slice()))
            .collect();
        let (bytes, rows) = param_merge::apply(&effect, prior.as_deref(), &inputs)?;
        log(&format!("param_merge: {} merges {rows} rows", effect.src));
        Ok(bytes)
    }
}
