//! The code of the `minecraft` package: the `jar` format, which reads what a
//! mod's jar declares to its loader, so a plan can tell what the loader
//! would refuse at launch. It reads the jar by range: its table, its
//! `fabric.mod.json`, `quilt.mod.json` or `mods.toml`, and the jars inside it
//! that hold mods of their own.

use std::cell::RefCell;
use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:minecraft;

            world minecraft {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/format@1.0.0;
            }
        ",
        world: "umodm-index:minecraft/minecraft",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
    });

    use super::Package;
    export!(Package with_types_in self);
}

mod compile;
mod declared;
mod versions;
mod zip;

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
        _files: Vec<format::File>,
        pieces: Vec<format::Piece>,
    ) -> Result<Option<format::Compiled>, String> {
        log_panics();
        if name != "jar" {
            return Err(format!("no format named {name}"));
        }
        let is_jar = |path: &str| path.len() > 4 && path.to_lowercase().ends_with(".jar");
        if paths.is_empty() || !paths.iter().all(|file| is_jar(&file.path)) {
            return Ok(None);
        }
        // A range not read yet is asked for, every jar's at once.
        let pending: RefCell<Vec<format::Extent>> = RefCell::new(Vec::new());
        let mut jars = Vec::with_capacity(paths.len());
        for file in &paths {
            let read = |offset: u64, length: u64| -> Option<Vec<u8>> {
                let offset = offset.min(file.size);
                let length = length.min(file.size - offset);
                let have = pieces.iter().find(|piece| {
                    piece.path == file.path
                        && piece.offset <= offset
                        && offset + length <= piece.offset + piece.bytes.len() as u64
                });
                if let Some(piece) = have {
                    let start = usize::try_from(offset - piece.offset).ok()?;
                    let end = start + usize::try_from(length).ok()?;
                    return Some(piece.bytes[start..end].to_vec());
                }
                pending.borrow_mut().push(format::Extent {
                    path: file.path.clone(),
                    offset,
                    length,
                });
                None
            };
            jars.push((
                file.path.clone(),
                compile::read(&zip::Ranges {
                    size: file.size,
                    read: &read,
                }),
            ));
        }
        let pending = pending.take();
        if !pending.is_empty() {
            log(&format!("jar: reading {} ranges", pending.len()));
            return Ok(Some(format::Compiled::Need(pending)));
        }
        let Some(compiled) = compile::compile(jars) else {
            log("jar: no loader's mod");
            return Ok(None);
        };
        serde_json::to_string(&compiled)
            .map(|json| Some(format::Compiled::Done(json)))
            .map_err(|error| error.to_string())
    }
}
