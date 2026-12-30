//! The code of the `mele` package: the `moddesc` format, which reads a mod
//! made for ME3Tweaks Mod Manager and its `moddesc.ini`, or bare DLC folders,
//! and the `merge` transform, which applies the merges of those mods to the
//! game's packages.

use std::cell::RefCell;
use std::collections::HashMap;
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
                export umodm:plugin/transform@1.0.0;
                export umodm:plugin/transform-all@1.0.0;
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
mod merges;
mod mount;
mod terms;

use bindings::exports::umodm::plugin::{format, transform, transform_all};
use bindings::umodm::plugin::log::log;
use merges::Starts;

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
        if name != "moddesc" {
            return Err(format!("no format named {name}"));
        }
        let sizes: HashMap<String, u64> = paths
            .iter()
            .map(|file| (file.path.clone(), file.size))
            .collect();
        let paths: Vec<String> = paths.into_iter().map(|file| file.path).collect();
        let read = |wanted: &str| {
            files
                .iter()
                .find(|file| file.path == wanted)
                .map(|file| file.bytes.as_slice())
        };
        // A larger piece of a file comes after a smaller one.
        let start = |wanted: &str| {
            let piece = pieces.iter().rev().find(|piece| piece.path == wanted);
            piece.map(|piece| piece.bytes.as_slice())
        };
        let starts = Starts {
            sizes: &|file| sizes.get(file).copied().unwrap_or(0),
            read: &start,
            wanted: RefCell::default(),
        };
        let compiled = compile::compile(&paths, &read, &starts)?;
        let wanted = starts.wanted.take();
        if !wanted.is_empty() {
            let need = wanted.into_iter().map(|(path, length)| format::Extent {
                path,
                offset: 0,
                length,
            });
            return Ok(Some(format::Compiled::Need(need.collect())));
        }
        let Some(compiled) = compiled else {
            log("moddesc: no moddesc.ini, and no DLC folder");
            return Ok(None);
        };
        log(&format!(
            "moddesc: {} options, {} choices, {} merges, {} notes",
            compiled.options.len(),
            compiled.choices.len(),
            compiled.merges.len(),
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
        params: String,
    ) -> Result<Vec<u8>, String> {
        <Self as transform_all::Guest>::apply(name, vec![effect], prior, inputs, params)
    }
}

impl transform_all::Guest for Package {
    fn apply(
        name: String,
        effects: Vec<String>,
        prior: Option<Vec<u8>>,
        inputs: Vec<transform::Input>,
        _params: String,
    ) -> Result<Vec<u8>, String> {
        log_panics();
        if name != "merge" {
            return Err(format!("no transform named {name}"));
        }
        let inputs = inputs.into_iter().map(|input| (input.name, input.bytes));
        merge::transform::apply(&effects, prior.as_deref(), inputs.collect())
    }
}
