//! What a mod's own file tells its loader: `fabric.mod.json`
//! (<https://wiki.fabricmc.net/documentation:fabric_mod_json_spec>, read as
//! `V1ModMetadataParser` of FabricMC/fabric-loader does), `quilt.mod.json`
//! (RFC 2 of QuiltMC/rfcs), and the `mods.toml` of Forge and NeoForge.

use serde_json::Value;

use crate::versions::{Asks, Bare, maven, requirement};

/// A mod as its file declares it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Declared {
    /// Empty for a jar that only holds others.
    pub id: String,
    /// The loader that reads its file.
    pub loader: &'static str,
    pub version: String,
    pub name: String,
    /// `client`, `server`, or empty for both.
    pub side: String,
    /// The ids it goes by besides its own, each with a version of its own
    /// or none.
    pub provides: Vec<(String, Option<String>)>,
    pub depends: Vec<(String, Asks)>,
    pub breaks: Vec<(String, Asks)>,
    /// What it needs on one side only, with that side: umodm's needs hold on
    /// both.
    pub sided: Vec<(String, String)>,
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
        return Err("the mod's id is missing".to_owned());
    }
    Ok(Declared {
        loader: "fabric",
        sided: Vec::new(),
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
        .ok_or_else(|| "quilt_loader is missing".to_owned())?;
    let id = text(loader, "id");
    if id.is_empty() {
        return Err("the mod's id is missing".to_owned());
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
                            "the mod needs one of these mods: {}. Check that you have one",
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
        loader: "quilt",
        sided: Vec::new(),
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

/// Reads the `mods.toml` of Forge or NeoForge
/// (<https://docs.neoforged.net/docs/gettingstarted/modfiles>), whose jar
/// carries the version `built`: one declaration per mod, for a jar may hold
/// several.
pub fn forge(bytes: &[u8], built: Option<&str>) -> Result<Vec<Declared>, String> {
    let source = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
    let source = source.strip_prefix('\u{FEFF}').unwrap_or(source);
    let file: toml::Table = source.parse().map_err(|error: toml::de::Error| {
        // Its own text spans lines.
        error.message().replace('\n', " ")
    })?;
    let file = serde_json::to_value(file).map_err(|error| error.to_string())?;
    let mods = file.get("mods").and_then(Value::as_array);
    let declared: Vec<Declared> = mods
        .into_iter()
        .flatten()
        .filter(|own| !text(own, "modId").is_empty())
        .map(|own| {
            let id = text(own, "modId");
            let version = match text(own, "version") {
                version if version.contains("${") => built.unwrap_or_default().to_owned(),
                version => version,
            };
            // The ids of the mods it stands in for: Forgified Fabric API answers to
            // `fabric-api`.
            let provides = own.get("provides").map(texts).unwrap_or_default();
            let mut declared = Declared {
                name: text(own, "displayName"),
                version,
                provides: provides
                    .into_iter()
                    .map(|id| (id.to_owned(), None))
                    .collect(),
                ..Declared::default()
            };
            let needs = file.get("dependencies").and_then(|all| all.get(&id));
            for need in needs.and_then(Value::as_array).into_iter().flatten() {
                let on = text(need, "modId");
                // Forge says `mandatory`, NeoForge `type`.
                let kind = match need.get("type").and_then(Value::as_str) {
                    Some(kind) => kind.to_lowercase(),
                    None if need.get("mandatory") == Some(&Value::Bool(false)) => {
                        "optional".to_owned()
                    }
                    None => "required".to_owned(),
                };
                let asked = maven(&text(need, "versionRange"));
                let sided = text(need, "side").to_lowercase();
                match kind.as_str() {
                    // The game and the loader are there on both sides.
                    "required"
                        if (sided == "client" || sided == "server")
                            && !matches!(on.as_str(), "minecraft" | "neoforge" | "forge") =>
                    {
                        declared.sided.push((on, sided));
                    }
                    "required" => declared.depends.push((on, asked)),
                    "incompatible" => declared.breaks.push((on, asked)),
                    _ => {}
                }
            }
            declared.id = id;
            declared
        })
        .collect();
    if declared.is_empty() {
        return Err("it lists no mod".to_owned());
    }
    Ok(declared)
}

/// The jars inside a Forge or NeoForge mod, by its `META-INF/jarjar/metadata.json`.
pub fn jarjar(bytes: &[u8]) -> Vec<String> {
    json(bytes)
        .ok()
        .as_ref()
        .and_then(|file| file.get("jars")?.as_array())
        .into_iter()
        .flatten()
        .map(|jar| text(jar, "path"))
        .filter(|path| !path.is_empty())
        .collect()
}

/// The version a jar's manifest gives it.
pub fn manifest(bytes: &[u8]) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .find_map(|line| line.strip_prefix("Implementation-Version:"))
        .map(|version| version.trim().to_owned())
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
