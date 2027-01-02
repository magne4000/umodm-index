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
                export umodm:plugin/transform-parts@1.0.0;
                export umodm:plugin/modlist@1.0.0;
                export umodm:plugin/loaded@1.0.0;
            }
        ",
        world: "umodm-index:mele/mele",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
    });

    use super::Package;
    export!(Package with_types_in self);
}

mod asi;
mod compile;
mod egm;
mod folders;
mod ini;
mod lists;
pub mod merge;
mod merges;
mod mount;
mod proxy;
mod several;
mod terms;

use bindings::exports::umodm::plugin::{format, loaded, modlist, transform, transform_parts};
use bindings::umodm::plugin::log::log;
use merge::oodle;
use merge::package::{self, Heads};
use merge::transform::Content;
use merges::Starts;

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
            "bink_proxy" => Ok(proxy::told(&log, &files)),
            "autoload_enabler" => Ok(folders::autoload(&log, &files)),
            "texture_override" => Ok(folders::textures(&log, &files)),
            _ => Err(format!("no log named {name}")),
        }
    }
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

impl modlist::Guest for Package {
    fn read(name: String, file: String, bytes: Vec<u8>) -> Result<String, String> {
        known(&name)?;
        let list = lists::read(&file, &bytes)?;
        serde_json::to_string(&list).map_err(|error| error.to_string())
    }

    fn answers(
        name: String,
        mods: Vec<String>,
        paths: Vec<String>,
        files: Vec<modlist::File>,
    ) -> Result<String, String> {
        known(&name)?;
        let read = |wanted: &str| {
            let file = files.iter().find(|file| file.path == wanted);
            file.map(|file| file.bytes.as_slice())
        };
        let answers = lists::answers(&mods, &paths, &read)?;
        serde_json::to_string(&answers).map_err(|error| error.to_string())
    }
}

fn known(name: &str) -> Result<(), String> {
    log_panics();
    if name == "biq2" {
        return Ok(());
    }
    Err(format!("no list named {name}"))
}

impl transform::Guest for Package {
    fn apply(
        name: String,
        effect: String,
        prior: Option<Vec<u8>>,
        inputs: Vec<transform::Input>,
        params: String,
    ) -> Result<Vec<u8>, String> {
        check(&name)?;
        let effects = [effect];
        if let Some(made) = egm::apply(&effects, prior.as_deref(), &params)? {
            return Ok(made);
        }
        merge::transform::apply(&effects, prior.as_deref(), given(inputs))
    }
}

fn check(name: &str) -> Result<(), String> {
    log_panics();
    if name == "merge" {
        return Ok(());
    }
    Err(format!("no transform named {name}"))
}

fn given(inputs: Vec<transform::Input>) -> Vec<(String, Vec<u8>)> {
    let inputs = inputs.into_iter();
    inputs.map(|input| (input.name, input.bytes)).collect()
}

impl transform_parts::Guest for Package {
    fn apply(
        name: String,
        effects: Vec<String>,
        prior: Option<Vec<u8>>,
        inputs: Vec<transform::Input>,
        params: String,
    ) -> Result<transform_parts::Made, String> {
        check(&name)?;
        if let Some(made) = egm::apply(&effects, prior.as_deref(), &params)? {
            return Ok(transform_parts::Made {
                parts: vec![transform_parts::Part::Whole(made)],
                rest: Vec::new(),
                partly: None,
            });
        }
        let made = merge::transform::make(&effects, prior, given(inputs))?;
        let (rest, parts) = match made.content {
            Content::Whole(bytes) => (Vec::new(), vec![transform_parts::Part::Whole(bytes)]),
            Content::Parts(made) => {
                let rest = serde_json::to_vec(&made.heads).map_err(|error| error.to_string())?;
                let part = |part| match part {
                    package::Part::Head => transform_parts::Part::Late,
                    package::Part::Prior(range) => {
                        transform_parts::Part::Prior(transform_parts::Range {
                            offset: range.start as u64,
                            length: range.len() as u64,
                        })
                    }
                    package::Part::Block(bytes) => transform_parts::Part::Pack(bytes),
                };
                (rest, made.parts.into_iter().map(part).collect())
            }
        };
        let partly = made.partly.map(|partly| transform_parts::Partly {
            inputs: partly.inputs,
            told: partly.told,
        });
        Ok(transform_parts::Made {
            parts,
            rest,
            partly,
        })
    }

    fn pack(name: String, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
        check(&name)?;
        if bytes.is_empty() || bytes.len() > oodle::BLOCK {
            return Err(format!("{} bytes are no block of a package", bytes.len()));
        }
        Ok(oodle::compress(&bytes))
    }

    fn finish(name: String, rest: Vec<u8>, lengths: Vec<u64>) -> Result<Vec<Vec<u8>>, String> {
        check(&name)?;
        let heads: Heads = serde_json::from_slice(&rest).map_err(|error| error.to_string())?;
        heads.finish(&lengths)
    }

    fn same(name: String, told: String, inputs: Vec<transform::Input>) -> Result<bool, String> {
        check(&name)?;
        merge::transform::same(&told, given(inputs))
    }
}
