//! The code of the `starbound` package: the `mod` format, which compiles a mod
//! from the `_metadata` of its packs and folders.

use std::cell::RefCell;
use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:starbound;

            world starbound {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/format@1.0.0;
                export umodm:plugin/loaded@1.0.0;
            }
        ",
        world: "umodm-index:starbound/starbound",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
        additional_derives: [PartialEq],
    });

    use super::Package;
    export!(Package with_types_in self);
}

mod compile;
mod metadata;
mod pak;
mod started;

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
        pieces: Vec<format::Piece>,
    ) -> Result<Option<format::Compiled>, String> {
        log_panics();
        if name != "mod" {
            return Err(format!("no format named {name}"));
        }
        let bytes = |path: &str| {
            let file = files.iter().find(|file| file.path == path);
            file.map(|file| file.bytes.as_slice())
        };
        // A pack is read by range: a range not read yet is asked for, every
        // pack's at once.
        let pending: RefCell<Vec<format::Extent>> = RefCell::default();
        let range = |path: &str, offset: u64, length: u64| {
            let read = pieces.iter().find(|piece| {
                piece.path == path && piece.offset == offset && piece.bytes.len() as u64 == length
            });
            if read.is_none() {
                pending.borrow_mut().push(format::Extent {
                    path: path.to_owned(),
                    offset,
                    length,
                });
            }
            read.map(|piece| piece.bytes.as_slice())
        };
        let sizes: Vec<(&str, u64)> = paths
            .iter()
            .map(|file| (file.path.as_str(), file.size))
            .collect();
        let compiled = compile::compile(&sizes, &bytes, &range);
        let pending = pending.take();
        if !pending.is_empty() {
            return Ok(Some(format::Compiled::Need(pending)));
        }
        match compiled? {
            Some(compiled) => Ok(Some(format::Compiled::Done(compiled.to_string()))),
            None => {
                log("mod: no pack and no folder of assets, or an installer umodm reads");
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
        if name != "log" {
            return Err(format!("no log named {name}"));
        }
        Ok(started::told(&log, &files))
    }
}
