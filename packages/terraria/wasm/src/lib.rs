//! The code of the `terraria` package: the `tmod` format, which says what
//! Terraria a mod's `.tmod` files are made for. The game's layouts say where they
//! go.

use std::collections::BTreeSet;
use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:terraria;

            world terraria {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/format@1.0.0;
                export umodm:plugin/loaded@1.0.0;
            }
        ",
        world: "umodm-index:terraria/terraria",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
    });

    use super::Package;
    export!(Package with_types_in self);
}

mod tmod;
mod tmodloader;

use bindings::exports::umodm::plugin::{format, loaded};
use bindings::umodm::plugin::log::log;

struct Package;

/// Sends a panic's message to `log`: on `wasm32-unknown-unknown` a panic
/// traps and its message is lost otherwise (PLUGINS.md §7.5).
fn log_panics() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| std::panic::set_hook(Box::new(|info| log(&info.to_string()))));
}

/// Whether the end of `path` is `end`, which is in lower case.
fn ends(path: &str, end: &str) -> bool {
    path.to_ascii_lowercase().ends_with(end)
}

impl format::Guest for Package {
    fn compile(
        name: String,
        paths: Vec<format::ArtifactFile>,
        _files: Vec<format::File>,
        pieces: Vec<format::Piece>,
    ) -> Result<Option<format::Compiled>, String> {
        log_panics();
        if name != "tmod" {
            return Err(format!("no format named {name}"));
        }
        // umodm runs the installer, and asks again about what it installs.
        if paths
            .iter()
            .any(|file| ends(&file.path, "fomod/moduleconfig.xml"))
        {
            return Ok(None);
        }
        // One too short to say anything has nothing to read.
        let is_mod = |file: &&format::ArtifactFile| file.size > 4 && ends(&file.path, ".tmod");
        let mods = || paths.iter().filter(is_mod);
        if mods().next().is_none() {
            return Ok(None);
        }
        if pieces.is_empty() {
            let heads = mods().map(|file| format::Extent {
                path: file.path.clone(),
                offset: 0,
                length: file.size.min(tmod::HEAD),
            });
            return Ok(Some(format::Compiled::Need(heads.collect())));
        }
        // An item of the Workshop has a build of the mod for each tModLoader.
        let games = pieces.iter().filter_map(|piece| tmod::game(&piece.bytes));
        let games: BTreeSet<&str> = games.collect();
        if games.is_empty() {
            log("tmod: no file says what tModLoader built it");
            return Ok(None);
        }
        let told = serde_json::json!({ "id": "", "name": "", "builds": games });
        Ok(Some(format::Compiled::Done(told.to_string())))
    }
}

impl loaded::Guest for Package {
    fn read(
        name: String,
        log: String,
        files: Vec<loaded::File>,
    ) -> Result<loaded::Told, String> {
        log_panics();
        if name != "tmodloader" {
            return Err(format!("no log named {name}"));
        }
        Ok(tmodloader::told(&log, &files))
    }
}
