//! The code of the `bg3` package: the `pak` format, which compiles a
//! Baldur's Gate 3 mod from its paks (and their meta.lsx), loose data files
//! and Native Mod Loader plugins, and the `modsettings` writer, which writes
//! the game's load order, `modsettings.lsx`.
//!
//! The pak and LSX reading is [`bg3pak`], ported from the bg3-pak scratch
//! crate; its sources are in `NOTES.md` beside this crate's manifest.

use std::cell::RefCell;
use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:bg3;

            world bg3 {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/format@1.0.0;
                export umodm:plugin/writer@1.0.0;
            }
        ",
        world: "umodm-index:bg3/bg3",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
    });

    use super::Package;
    export!(Package with_types_in self);
}

// A library: the package uses part of its API, its tests the rest.
#[allow(dead_code, unused_imports)]
mod bg3pak;
mod compile;
#[cfg(test)]
mod fixture;
mod writer;

use bindings::exports::umodm::plugin::{format, writer as order_writer};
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
        if name != "pak" {
            return Err(format!("no format named {name}"));
        }
        let bytes = |path: &str| {
            files
                .iter()
                .find(|file| file.path == path)
                .or_else(|| {
                    files
                        .iter()
                        .find(|file| file.path.eq_ignore_ascii_case(path))
                })
                .map(|file| file.bytes.as_slice())
        };
        // A pak is read by range, never whole: its header, its file list,
        // then its meta.lsx. A range not read yet is asked for, every pak's
        // at once, so a mod of any number of paks takes three rounds.
        let pending: RefCell<Vec<format::Extent>> = RefCell::new(Vec::new());
        let range = |path: &str, offset: u64, len: u64| -> Result<Vec<u8>, String> {
            let file = paths
                .iter()
                .find(|file| file.path == path)
                .or_else(|| {
                    paths
                        .iter()
                        .find(|file| file.path.eq_ignore_ascii_case(path))
                })
                .ok_or_else(|| format!("{path} is not in the archive"))?;
            let offset = offset.min(file.size);
            let len = len.min(file.size - offset);
            if let Some(piece) = pieces.iter().find(|piece| {
                piece.path == file.path
                    && piece.offset <= offset
                    && offset + len <= piece.offset + piece.bytes.len() as u64
            }) {
                let start = usize::try_from(offset - piece.offset).map_err(|e| e.to_string())?;
                let end = start + usize::try_from(len).map_err(|e| e.to_string())?;
                return Ok(piece.bytes[start..end].to_vec());
            }
            let extent = format::Extent {
                path: file.path.clone(),
                offset,
                length: len,
            };
            let mut pending = pending.borrow_mut();
            if !pending.iter().any(|known| {
                known.path == extent.path
                    && known.offset == extent.offset
                    && known.length == extent.length
            }) {
                pending.push(extent);
            }
            Err(format!("{path}: bytes {offset}+{len} are not read yet"))
        };
        let names: Vec<String> = paths.iter().map(|file| file.path.clone()).collect();
        if compile::has_installer(&names) {
            log("pak: a FOMOD installer, which umodm reads");
            return Ok(None);
        }
        for pak in compile::module_paks(&names) {
            // Its error, if any, comes again from `compile` below.
            let _ = compile::read_module(pak, &range);
        }
        let pending = pending.take();
        if !pending.is_empty() {
            log(&format!("pak: reading {} ranges of paks", pending.len()));
            return Ok(Some(format::Compiled::Need(pending)));
        }
        let Some(compiled) = compile::compile(&names, &bytes, &range)? else {
            log("pak: no pak, loose data or native plugin");
            return Ok(None);
        };
        log(&format!(
            "pak: {} files, {} modules, {} dependencies, {} notes",
            compiled.files.len(),
            compiled.provides.len(),
            compiled.depends.len(),
            compiled.notes.len()
        ));
        serde_json::to_string(&compiled)
            .map(|json| Some(format::Compiled::Done(json)))
            .map_err(|error| error.to_string())
    }
}

impl order_writer::Guest for Package {
    fn render(
        name: String,
        entries: Vec<String>,
        prior: Option<Vec<u8>>,
        params: String,
        metadata: String,
    ) -> Result<Vec<u8>, String> {
        log_panics();
        if name != "modsettings" {
            return Err(format!("no writer named {name}"));
        }
        writer::render(&entries, prior.as_deref(), &params, &metadata)
    }
}
