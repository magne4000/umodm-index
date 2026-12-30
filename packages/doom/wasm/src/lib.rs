//! The code of the `doom` package: the `wad` format, which reads each WAD's
//! list of lumps, so umodm starts the game its maps are for.

use std::cell::RefCell;
use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:doom;

            world doom {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/format@1.0.0;
            }
        ",
        world: "umodm-index:doom/doom",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
    });

    use super::Package;
    export!(Package with_types_in self);
}

mod compile;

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
        pieces: Vec<format::Piece>,
    ) -> Result<Option<format::Compiled>, String> {
        log_panics();
        if name != "wad" {
            return Err(format!("no format named {name}"));
        }
        // A range not read yet is asked for, every WAD's at once: their
        // headers, then their lists of lumps.
        let pending: RefCell<Vec<format::Extent>> = RefCell::new(Vec::new());
        let read = |path: &str, offset: u64, length: u64| -> Option<Vec<u8>> {
            let size = paths.iter().find(|file| file.path == path)?.size;
            let offset = offset.min(size);
            let length = length.min(size - offset);
            let have = pieces.iter().find(|piece| {
                piece.path == path
                    && piece.offset <= offset
                    && offset + length <= piece.offset + piece.bytes.len() as u64
            });
            if let Some(piece) = have {
                let start = usize::try_from(offset - piece.offset).ok()?;
                let end = start + usize::try_from(length).ok()?;
                return Some(piece.bytes[start..end].to_vec());
            }
            pending.borrow_mut().push(format::Extent {
                path: path.to_owned(),
                offset,
                length,
            });
            None
        };
        let names: Vec<&str> = paths.iter().map(|file| file.path.as_str()).collect();
        let texts: Vec<&[u8]> = files.iter().map(|file| file.bytes.as_slice()).collect();
        let compiled = compile::compile(&names, &texts, &read);
        let pending = pending.take();
        if !pending.is_empty() {
            log(&format!("wad: reading {} ranges", pending.len()));
            return Ok(Some(format::Compiled::Need(pending)));
        }
        let Some(compiled) = compiled? else {
            log("wad: no WAD or DeHackEd patch");
            return Ok(None);
        };
        serde_json::to_string(&compiled)
            .map(|json| Some(format::Compiled::Done(json)))
            .map_err(|error| error.to_string())
    }
}
