//! The code of the `mele` package: its `pcc_merge` transform. It is a
//! stand-in until a real merge of cooked packages exists: it does not parse
//! the package, it appends one line per merge, naming the mod and its
//! records.

use std::sync::Once;

use serde::Deserialize;

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit",
        inline: "
            package umodm-index:mele;

            world mele {
                import umodm:plugin/log@1.0.0;
                export umodm:plugin/transform@1.0.0;
            }
        ",
        world: "umodm-index:mele/mele",
        // The interfaces live in umodm's package, not this inline one.
        generate_all,
    });

    use super::Package;
    export!(Package with_types_in self);
}

use bindings::exports::umodm::plugin::transform;
use bindings::umodm::plugin::log::log;

struct Package;

/// An effect's kind, read before the fields that kind carries.
#[derive(Deserialize)]
struct Effect {
    kind: String,
}

/// The fields of a `merge_package` effect the merge needs.
#[derive(Deserialize)]
struct Merge {
    src: String,
    records: Vec<String>,
}

/// Sends a panic's message to `log`: on `wasm32-unknown-unknown` a panic
/// traps and its message is lost otherwise (PLUGINS.md §7.5).
fn log_panics() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| std::panic::set_hook(Box::new(|info| log(&info.to_string()))));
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
        if name != "pcc_merge" {
            return Err(format!("no transform named {name}"));
        }
        let kind = serde_json::from_str::<Effect>(&effect)
            .map_err(|error| format!("bad effect: {error}"))?
            .kind;
        log(&format!("pcc_merge: {kind}, {} inputs", inputs.len()));
        if kind != "merge_package" {
            return Err(format!("pcc_merge cannot apply a {kind}"));
        }
        let merge = serde_json::from_str::<Merge>(&effect)
            .map_err(|error| format!("bad merge_package effect: {error}"))?;
        let mut bytes = prior.ok_or("merging into a missing package")?;
        let line = format!("+{}: {}\n", merge.src, merge.records.join(", "));
        bytes.extend_from_slice(line.as_bytes());
        Ok(bytes)
    }
}
