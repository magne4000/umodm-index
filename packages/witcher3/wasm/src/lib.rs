//! The code of the `witcher3` package: the `mod` format, which tells what a mod
//! changes of the game's own scripts, XML and menus, and what it asks to add to the
//! player's settings; and the `merge` transform, which makes one file of what several
//! mods change of one, as Script Merger does.

use std::collections::HashMap;
use std::sync::Once;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:witcher3;

            world witcher3 {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/format@1.0.0;
                export umodm:plugin/transform@1.0.0;
                export umodm:plugin/transform-all@1.0.0;
            }
        ",
        world: "umodm-index:witcher3/witcher3",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
    });

    use super::Package;
    export!(Package with_types_in self);
}

mod bundle;
mod make;
mod merge;
mod mod_file;
mod settings;
mod tell;
mod text;

use bindings::exports::umodm::plugin::{format, transform, transform_all};
use bindings::umodm::plugin::log::log;
use tell::Told;

struct Package;

/// Sends a panic's message to `log`: on `wasm32-unknown-unknown` a panic
/// traps and its message is lost otherwise (PLUGINS.md §7.5).
fn log_panics() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| std::panic::set_hook(Box::new(|info| log(&info.to_string()))));
}

/// Whether a FOMOD installer says where the files of `paths` go: umodm reads it, then
/// asks about the files it installs.
fn has_installer(paths: &[format::ArtifactFile]) -> bool {
    let is = |file: &format::ArtifactFile| {
        let path = file.path.to_ascii_lowercase();
        path == "fomod/moduleconfig.xml" || path.ends_with("/fomod/moduleconfig.xml")
    };
    paths.iter().any(is)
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
        if has_installer(&paths) {
            return Ok(None);
        }
        let paths: Vec<(&str, u64)> = { paths.iter() }
            .map(|file| (file.path.as_str(), file.size))
            .collect();
        let files: HashMap<&str, &[u8]> = { files.iter() }
            .map(|file| (file.path.as_str(), file.bytes.as_slice()))
            .collect();
        let pieces: HashMap<(&str, u64), &[u8]> = { pieces.iter() }
            .map(|piece| ((piece.path.as_str(), piece.offset), piece.bytes.as_slice()))
            .collect();
        Ok(match tell::tell(&paths, &files, pieces) {
            None => None,
            Some(Told::Need(ranges)) => {
                let ranges = ranges
                    .into_iter()
                    .map(|(path, offset, length)| format::Extent {
                        path,
                        offset,
                        length,
                    });
                Some(format::Compiled::Need(ranges.collect()))
            }
            Some(Told::Mod(told)) => {
                log(&format!(
                    "mod: {} merges, {} settings",
                    told.merges.len(),
                    told.settings.len()
                ));
                let json = serde_json::to_string(&told).map_err(|error| error.to_string())?;
                Some(format::Compiled::Done(json))
            }
        })
    }
}

/// Makes one file of the merges `effects`, each as JSON.
fn merge_all(
    name: &str,
    effects: &[String],
    prior: Option<&[u8]>,
    inputs: &[transform::Input],
) -> Result<Vec<u8>, String> {
    log_panics();
    if name != "merge" {
        return Err(format!("no transform named {name}"));
    }
    let effects: Result<Vec<make::Effect>, String> = { effects.iter() }
        .map(|text| serde_json::from_str(text).map_err(|error| format!("invalid effect: {error}")))
        .collect();
    let inputs: Vec<(&str, &[u8])> = { inputs.iter() }
        .map(|input| (input.name.as_str(), input.bytes.as_slice()))
        .collect();
    make::make(&effects?, prior, &inputs, &mut |left| log(&left))
}

impl transform::Guest for Package {
    fn apply(
        name: String,
        effect: String,
        prior: Option<Vec<u8>>,
        inputs: Vec<transform::Input>,
        _params: String,
    ) -> Result<Vec<u8>, String> {
        merge_all(&name, &[effect], prior.as_deref(), &inputs)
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
        merge_all(&name, &effects, prior.as_deref(), &inputs)
    }
}
