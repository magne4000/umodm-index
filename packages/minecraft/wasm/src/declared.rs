//! What a mod's own file tells its loader: `fabric.mod.json`
//! (<https://wiki.fabricmc.net/documentation:fabric_mod_json_spec>, read as
//! `V1ModMetadataParser` of FabricMC/fabric-loader does) and `quilt.mod.json`
//! (RFC 2 of QuiltMC/rfcs).

use serde_json::Value;

use crate::versions::{Asks, Bare, requirement};

/// A mod as its file declares it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Declared {
    pub id: String,
    pub version: String,
    pub name: String,
    /// `client`, `server`, or empty for both.
    pub side: String,
    /// The ids it goes by besides its own, each with a version of its own
    /// or none.
    pub provides: Vec<(String, Option<String>)>,
    pub depends: Vec<(String, Asks)>,
    pub breaks: Vec<(String, Asks)>,
    /// The jars inside it.
    pub jars: Vec<String>,
    /// What this could not say in umodm's terms.
    pub notes: Vec<String>,
}

/// The JSON of a mod's file, read as leniently as the loaders do: a control
/// character inside a text is taken for a space.
fn json(bytes: &[u8]) -> Result<Value, String> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let clean: Vec<u8> = bytes
        .iter()
        .map(|&byte| if byte < b' ' { b' ' } else { byte })
        .collect();
    serde_json::from_slice(&clean).map_err(|error| error.to_string())
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn side(value: Option<&Value>) -> String {
    match value.and_then(Value::as_str) {
        Some(side @ ("client" | "server")) => side.to_owned(),
        Some("dedicated_server") => "server".to_owned(),
        _ => String::new(),
    }
}

/// The texts in `value`: one, or a list of them.
fn texts(value: &Value) -> Vec<&str> {
    match value {
        Value::String(text) => vec![text],
        Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// Reads a `fabric.mod.json`.
pub fn fabric(bytes: &[u8]) -> Result<Declared, String> {
    let file = json(bytes)?;
    let asks = |key: &str| -> Vec<(String, Asks)> {
        file.get(key)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(id, versions)| (id.clone(), requirement(texts(versions), Bare::Exactly)))
            .collect()
    };
    let id = text(&file, "id");
    if id.is_empty() {
        return Err("it names no id".to_owned());
    }
    Ok(Declared {
        version: text(&file, "version"),
        name: text(&file, "name"),
        side: side(file.get("environment")),
        provides: file
            .get("provides")
            .map(texts)
            .unwrap_or_default()
            .into_iter()
            .map(|id| (id.to_owned(), None))
            .collect(),
        depends: asks("depends"),
        breaks: asks("breaks"),
        jars: file
            .get("jars")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|jar| text(jar, "file"))
            .filter(|file| !file.is_empty())
            .collect(),
        notes: Vec::new(),
        id,
    })
}

/// Reads a `quilt.mod.json`.
pub fn quilt(bytes: &[u8]) -> Result<Declared, String> {
    let file = json(bytes)?;
    let loader = file
        .get("quilt_loader")
        .ok_or_else(|| "it has no quilt_loader".to_owned())?;
    let id = text(loader, "id");
    if id.is_empty() {
        return Err("it names no id".to_owned());
    }
    let mut notes = Vec::new();
    let mut asks = |key: &str| -> Vec<(String, Asks)> {
        let list = loader.get(key).and_then(Value::as_array);
        list.into_iter()
            .flatten()
            .filter_map(|entry| match entry {
                Value::String(id) => Some((bare_id(id), Asks::Any)),
                Value::Object(entry) => {
                    let optional = entry.get("optional") == Some(&Value::Bool(true));
                    if optional || entry.contains_key("unless") {
                        return None;
                    }
                    let versions = entry.get("versions").or_else(|| entry.get("version"));
                    let id = bare_id(entry.get("id")?.as_str()?);
                    Some((id, quilt_versions(versions)))
                }
                // Any one of several.
                Value::Array(any) => {
                    let ids: Vec<String> = any
                        .iter()
                        .filter_map(|one| one.as_str().or_else(|| one.get("id")?.as_str()))
                        .map(bare_id)
                        .collect();
                    if key == "depends" {
                        notes.push(format!(
                            "it needs one of {}, which umodm does not check",
                            ids.join(", ")
                        ));
                    }
                    None
                }
                _ => None,
            })
            .collect()
    };
    let depends = asks("depends");
    let breaks = asks("breaks");
    Ok(Declared {
        version: text(loader, "version"),
        name: loader
            .get("metadata")
            .map(|metadata| text(metadata, "name"))
            .unwrap_or_default(),
        side: side(file.pointer("/minecraft/environment")),
        provides: loader
            .get("provides")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|provided| match provided {
                Value::String(id) => Some((bare_id(id), None)),
                provided => {
                    let version = text(provided, "version");
                    let id = provided.get("id")?.as_str()?;
                    Some((bare_id(id), Some(version).filter(|v| !v.is_empty())))
                }
            })
            .collect(),
        depends,
        breaks,
        jars: loader
            .get("jars")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        notes,
        id,
    })
}

/// The id in `group:id`.
fn bare_id(id: &str) -> String {
    id.rsplit(':').next().unwrap_or(id).to_owned()
}

/// A Quilt version constraint: a text, a list any of which holds, or an
/// object of `any` or `all`, which only a list of texts is read of.
fn quilt_versions(versions: Option<&Value>) -> Asks {
    match versions {
        Some(Value::Object(object)) => match (object.get("any"), object.get("all")) {
            (Some(any), _) => requirement(texts(any), Bare::SameMajor),
            (_, Some(all)) => requirement([texts(all).join(" ").as_str()], Bare::SameMajor),
            _ => Asks::Any,
        },
        Some(versions) => requirement(texts(versions), Bare::SameMajor),
        None => Asks::Any,
    }
}
