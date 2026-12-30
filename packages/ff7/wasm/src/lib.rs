//! The code of the `ff7` package: the `iro` container, which reads 7th
//! Heaven's archives, and the `seventh_heaven` format, which compiles a 7th
//! Heaven mod and its `mod.xml`.
//!
//! The IRO reader, the LZMA decoder and the `mod.xml` reading are ported
//! from gelnika's `ff7-mods` crate (MIT OR Apache-2.0); 7th Heaven's own
//! source is the reference for what a manifest means.

use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:ff7;

            world ff7 {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/container@1.0.0;
                export umodm:plugin/format@1.0.0;
            }
        ",
        world: "umodm-index:ff7/ff7",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
    });

    use super::Package;
    export!(Package with_types_in self);
}

mod compile;
#[cfg(test)]
mod fixture;
mod iro;
mod lzma;
mod manifest;
mod when;

use bindings::exports::umodm::plugin::{container, format};
use bindings::umodm::plugin::log::log;

struct Package;

/// Sends a panic's message to `log`: on `wasm32-unknown-unknown` a panic
/// traps and its message is lost otherwise (PLUGINS.md §7.5).
fn log_panics() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| std::panic::set_hook(Box::new(|info| log(&info.to_string()))));
}

impl container::Guest for Package {
    fn read_table(
        name: String,
        size: u64,
        chunks: Vec<container::Chunk>,
    ) -> Result<container::Table, String> {
        log_panics();
        if name != "iro" {
            return Err(format!("no container named {name}"));
        }
        let chunks: Vec<(u64, &[u8])> = chunks
            .iter()
            .map(|chunk| (chunk.offset, chunk.bytes.as_slice()))
            .collect();
        Ok(
            match iro::read_table(size, &chunks).map_err(|error| error.to_string())? {
                iro::Table::Need(spans) => container::Table::Need(
                    spans
                        .into_iter()
                        .map(|(offset, length)| container::Span { offset, length })
                        .collect(),
                ),
                iro::Table::Entries(entries) => {
                    log(&format!("iro: {} entries", entries.len()));
                    container::Table::Entries(
                        entries
                            .into_iter()
                            .map(|e| container::Entry {
                                path: e.path,
                                offset: e.offset,
                                length: e.length,
                                encoded: e.encoded,
                            })
                            .collect(),
                    )
                }
            },
        )
    }

    fn decode(name: String, path: String, stored: Vec<u8>) -> Result<Vec<u8>, String> {
        log_panics();
        if name != "iro" {
            return Err(format!("no container named {name}"));
        }
        iro::decode(&path, &stored).map_err(|error| error.to_string())
    }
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
        if name != "seventh_heaven" {
            return Err(format!("no format named {name}"));
        }
        let mod_xml = files
            .iter()
            .find(|file| file.path.eq_ignore_ascii_case("mod.xml"));
        if mod_xml.is_none()
            && paths
                .iter()
                .any(|path| path.eq_ignore_ascii_case("mod.xml"))
        {
            return Err("mod.xml is listed but its bytes were not given".into());
        }
        if mod_xml.is_none() && compile::has_installer(&paths) {
            log("seventh_heaven: a FOMOD installer, which umodm reads");
            return Ok(None);
        }
        let compiled = compile::compile(&paths, mod_xml.map(|file| file.bytes.as_slice()))
            .map_err(|error| error.to_string())?;
        log(&format!(
            "seventh_heaven: {} files, {} options, {} choices, {} patches, {} notes",
            compiled.files.len(),
            compiled.options.len(),
            compiled.choices.len(),
            compiled.patches.len(),
            compiled.notes.len()
        ));
        serde_json::to_string(&compiled)
            .map(|json| Some(format::Compiled::Done(json)))
            .map_err(|error| error.to_string())
    }
}
