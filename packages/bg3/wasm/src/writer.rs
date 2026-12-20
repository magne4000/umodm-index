//! The `modsettings` writer: `PlayerProfiles/Public/modsettings.lsx` from the
//! pak plane's order.
//!
//! The game loads the modules its `Mods` list names, in order, the last
//! winning, after the base module (GustavX since Patch 8, GustavDev
//! before). Each entry is a mod id; its metadata, as the `pak` format
//! compiled it ([`crate::compile`]), names the modules of its paks. A mod
//! with none (override paks only) adds nothing. [`bg3pak::render_modsettings`]
//! keeps what the prior file holds besides the mod list: its header, its
//! base module entry as the game wrote it, and every other node; it starts
//! a Patch 8 file when there is none. Sources in wasm/NOTES.md.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::bg3pak::{self, ModMeta};
use crate::compile::field;

/// Renders modsettings.lsx: `entries` the mod ids in load order,
/// `metadata` the JSON array of each one's library metadata (member path ->
/// field -> value).
pub fn render(
    entries: &[String],
    prior: Option<&[u8]>,
    params: &str,
    metadata: &str,
) -> Result<Vec<u8>, String> {
    match serde_json::from_str::<Value>(params) {
        Ok(Value::Object(map)) if map.is_empty() => {}
        Ok(Value::Null) => {}
        Err(_) if params.trim().is_empty() => {}
        _ => return Err(format!("modsettings takes no writer_params, not {params}")),
    }
    let metadata: Vec<BTreeMap<String, BTreeMap<String, Value>>> =
        serde_json::from_str(metadata).map_err(|error| format!("bad metadata: {error}"))?;
    if metadata.len() != entries.len() {
        return Err(format!(
            "{} entries but {} metadata objects",
            entries.len(),
            metadata.len()
        ));
    }
    let mut mods: Vec<ModMeta> = Vec::new();
    let mut owners: Vec<&str> = Vec::new();
    for (entry, members) in entries.iter().zip(&metadata) {
        for module in modules(members).map_err(|error| format!("mod {entry}: {error}"))? {
            if let Some(at) = mods
                .iter()
                .position(|m| m.uuid.eq_ignore_ascii_case(&module.uuid))
            {
                return Err(format!(
                    "mods {} and {entry} both ship module {} ({}): the game loads it once; \
                     keep one of them",
                    owners[at], module.uuid, module.name
                ));
            }
            mods.push(module);
            owners.push(entry);
        }
    }
    bg3pak::render_modsettings(prior, &mods).map_err(|error| error.to_string())
}

/// The modules of one mod: each member whose metadata has a `UUID`, by
/// `Order`, then by member path.
fn modules(members: &BTreeMap<String, BTreeMap<String, Value>>) -> Result<Vec<ModMeta>, String> {
    let mut found: Vec<(i64, ModMeta)> = Vec::new();
    for (member, fields) in members {
        let text = |key: &str| -> Option<String> {
            match fields.get(key)? {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            }
        };
        let Some(uuid) = text(field::UUID).map(|u| u.trim().to_owned()) else {
            continue;
        };
        let version64 = text(field::VERSION64)
            .map(|v| {
                v.trim()
                    .parse::<i64>()
                    .map_err(|_| format!("{member}: Version64 {v:?} is not a 64-bit integer"))
            })
            .transpose()?;
        let publish_handle = text(field::PUBLISH_HANDLE)
            .map(|v| {
                v.trim()
                    .parse::<u64>()
                    .map_err(|_| format!("{member}: PublishHandle {v:?} is not a 64-bit integer"))
            })
            .transpose()?;
        let order = fields
            .get(field::ORDER)
            .and_then(Value::as_i64)
            .unwrap_or(i64::MAX);
        found.push((
            order,
            ModMeta {
                folder: text(field::FOLDER).unwrap_or_default(),
                name: text(field::NAME).unwrap_or_default(),
                version64,
                publish_handle,
                md5: text(field::MD5),
                dependencies: Vec::new(),
                uuid,
            },
        ));
    }
    // Stable: members are in path order already.
    found.sort_by_key(|(order, _)| *order);
    Ok(found.into_iter().map(|(_, module)| module).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bg3pak::read_modsettings;

    const LIB: &str = r#"{"FixtureLib.pak": {"UUID": "f1c7a2e0-0000-4000-8000-00000000011b", "Folder": "FixtureLib", "Name": "Fixture Lib", "Version64": "36028797018963968"}}"#;
    const MOD: &str = r#"{"FixtureMod.pak": {"UUID": "f1c7a2e0-0000-4000-8000-0000000000b3", "Folder": "FixtureMod", "Name": "Fixture Mod", "Version64": "36310278438125572"}}"#;

    fn entries(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    fn uuids(bytes: &[u8]) -> Vec<String> {
        read_modsettings(bytes)
            .expect("reads back")
            .into_iter()
            .map(|m| m.uuid)
            .collect()
    }

    /// Checks the `mods` fixture's case `name` expects the file the writer
    /// renders for `ids` and `metadata`, with no prior file.
    fn case_expects(name: &str, ids: &[&str], metadata: &str) {
        let rendered = render(&entries(ids), None, "{}", metadata).expect("renders");
        let text = String::from_utf8(rendered).expect("UTF-8");
        let case = std::fs::read_to_string(format!(
            "{}/../fixtures/mods/cases/{name}/case.toml",
            env!("CARGO_MANIFEST_DIR")
        ))
        .expect("the case exists");
        assert!(
            case.contains(&format!("text = '''\n{text}'''")),
            "{name}'s modsettings.lsx is not what the writer renders:\n{text}"
        );
    }

    /// A fresh Patch 8 file, GustavX, then the library, then the mod that
    /// needs it; then a chosen variant's module alone.
    #[test]
    fn the_case_fixtures_expect_what_the_writer_renders() {
        case_expects(
            "dependency-first",
            &["fixture-lib", "fixture-mod"],
            &format!("[{LIB}, {MOD}]"),
        );
        case_expects(
            "variant-choice",
            &["lanterns"],
            r#"[{"Dim/Lanterns.pak": {"UUID": "f1c7a2e0-0000-4000-8000-0000000007c5", "Folder": "Lanterns", "Name": "Lanterns", "Version64": "36169534507319296"}}]"#,
        );
    }

    #[test]
    fn lists_each_mods_modules_in_order_after_the_prior_base() {
        let prior = br#"<?xml version="1.0" encoding="UTF-8"?>
<save><version major="4" minor="7" revision="1" build="200"/><region id="ModuleSettings"><node id="root"><children><node id="Mods"><children><node id="ModuleShortDesc"><attribute id="Folder" type="LSString" value="GustavDev"/><attribute id="MD5" type="LSString" value=""/><attribute id="Name" type="LSString" value="GustavDev"/><attribute id="PublishHandle" type="uint64" value="0"/><attribute id="UUID" type="guid" value="28ac9ce2-2aba-8cda-b3b5-6e922f71b6b8"/><attribute id="Version64" type="int64" value="36028797018963968"/></node><node id="ModuleShortDesc"><attribute id="Folder" type="LSString" value="Gone"/><attribute id="UUID" type="guid" value="00000000-0000-0000-0000-00000000dead"/></node></children></node></children></node></region></save>"#;
        // Two modules in one mod: Order puts the second path first; a member
        // without a UUID (an override pak) adds nothing.
        let two = r#"{"A.pak": {"UUID": "aaaaaaaa-0000-0000-0000-000000000001", "Folder": "A", "Name": "A", "Order": 1, "PublishHandle": "18446744073709551615", "MD5": "abc"},
                      "B.pak": {"UUID": "bbbbbbbb-0000-0000-0000-000000000002", "Folder": "B", "Name": "B", "Version64": 1, "Order": 0},
                      "C.pak": {}}"#;
        let rendered = render(
            &entries(&["two", "lib", "none"]),
            Some(prior),
            "",
            &format!("[{two}, {LIB}, {{}}]"),
        )
        .expect("renders");
        assert_eq!(
            uuids(&rendered),
            [
                "28ac9ce2-2aba-8cda-b3b5-6e922f71b6b8",
                "bbbbbbbb-0000-0000-0000-000000000002",
                "aaaaaaaa-0000-0000-0000-000000000001",
                "f1c7a2e0-0000-4000-8000-00000000011b",
            ]
        );
        let read = read_modsettings(&rendered).expect("reads back");
        assert_eq!(read[2].publish_handle, Some(u64::MAX));
        assert_eq!(read[2].md5.as_deref(), Some("abc"));
        assert_eq!(read[1].version64, Some(1));
        let text = String::from_utf8(rendered).expect("UTF-8");
        assert!(text.contains(r#"<version major="4" minor="7" revision="1" build="200"/>"#));
    }

    #[test]
    fn refuses_one_module_in_two_mods() {
        let error = render(
            &entries(&["lib", "copy"]),
            None,
            "{}",
            &format!("[{LIB}, {LIB}]"),
        )
        .expect_err("a module twice");
        assert!(
            error.contains("mods lib and copy both ship module"),
            "{error}"
        );
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        let one = entries(&["lib"]);
        let lib = format!("[{LIB}]");
        assert!(render(&one, None, r#"{"base": "GustavDev"}"#, &lib).is_err());
        assert!(render(&one, None, "{}", "[]").is_err());
        assert!(
            render(
                &one,
                None,
                "{}",
                r#"[{"A.pak": {"UUID": "a", "Version64": "x"}}]"#
            )
            .is_err()
        );
        assert!(
            render(
                &one,
                Some(b"<save><region id=\"Other\"/></save>"),
                "{}",
                &lib
            )
            .is_err()
        );
    }
}
