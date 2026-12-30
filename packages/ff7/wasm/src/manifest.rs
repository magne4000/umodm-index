//! `mod.xml`, read as 7th Heaven reads it (`AppWrapper/Profile.cs`'s
//! `ModInfo`, `ModFolder`, `ConditionalFolder`, `ActiveWhen` and
//! `ConfigOption`).
//!
//! Ported from gelnika's `ff7-mods` crate (`crates/ff7-mods/src/modinfo.rs`,
//! MIT OR Apache-2.0), and brought back to 7th Heaven's own reading where the
//! two part: an `<ActiveWhen>` element replaces the attribute rather than
//! joining it, and a `ModFolder`'s other children are not read.
//!
//! Element names are compared as 7th Heaven's XPath compares them, with
//! case; the names of condition elements without case, as its tables do.
//! What this format cannot honour becomes a line of [`Manifest::notes`].

use core::fmt;

use roxmltree::{Document, Node, ParsingOptions};

/// How deep a condition may nest before it is refused. Real manifests nest
/// two or three deep.
const MAX_DEPTH: usize = 64;

/// Why a `mod.xml` cannot be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// It is not well-formed XML.
    Xml(String),
    /// Its root element is not `<ModInfo>`.
    Root(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Xml(error) => write!(f, "mod.xml is not well-formed XML: {error}"),
            Error::Root(name) => write!(f, "mod.xml's root element is <{name}>, not <ModInfo>"),
        }
    }
}

/// What `mod.xml` says that compiling a mod needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    /// `<ID>`, trimmed.
    pub id: String,
    /// `<Name>`, trimmed.
    pub name: String,
    /// `<Version>`, trimmed, `,` read as `.` as 7th Heaven reads it; none
    /// when there is no `<Version>`.
    pub version: Option<String>,
    /// The preview files it names, as written.
    pub previews: Vec<String>,
    /// Every `<ConfigOption>`, in manifest order.
    pub options: Vec<ConfigOption>,
    /// Every `<ModFolder>` and `<Conditional>`, in manifest order.
    pub folders: Vec<Folder>,
    /// Every `<FFNxConfig>` key, in manifest order.
    pub ffnx: Vec<FfnxSetting>,
    /// Every `<Compatibility><Require>`: the mods it needs active.
    pub requires: Vec<CompatEntry>,
    /// Every `<Compatibility><Forbid>`: the mods it cannot run beside.
    pub forbids: Vec<CompatEntry>,
    /// Every `<OrderConstraints><Before>`'s text, trimmed: the mods it sits
    /// above in 7th Heaven's list.
    pub before: Vec<String>,
    /// Every `<OrderConstraints><After>`'s text, trimmed: the mods it sits
    /// below.
    pub after: Vec<String>,
    /// What it asks for beyond files, one line each, in manifest order.
    pub notes: Vec<String>,
}

/// One child of `<FFNxConfig>`: an FFNx option 7th Heaven sets in
/// `FFNx.toml` before the game starts (`GameLauncher`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FfnxSetting {
    /// The element's name: the option's key.
    pub key: String,
    /// Its value.
    pub value: FfnxValue,
    /// Its attributes, trimmed: each a `ConfigOption` id and the value it
    /// must have.
    pub when: Vec<(String, String)>,
}

/// A `<Require>` or `<Forbid>`, as `CompatEntry` reads one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompatEntry {
    /// The `ModID` attribute, trimmed: the other mod's `<ID>`.
    pub mod_id: String,
    /// The element's text, trimmed: the other mod, for people.
    pub description: String,
    /// The `Versions` attribute split on `,`, each trimmed; none when it is
    /// absent, which accepts any version.
    pub versions: Option<Vec<String>>,
}

/// An [`FfnxSetting`]'s value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FfnxValue {
    /// One value: the element's text, trimmed.
    One(String),
    /// A list: each child element's text, which 7th Heaven writes as a list
    /// of strings.
    List(Vec<String>),
}

/// A `<ConfigOption>`: a choice the player makes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigOption {
    /// `<ID>`, trimmed.
    pub id: String,
    /// `<Name>`, trimmed.
    pub name: String,
    /// `<Type>`: `Bool` or `List`.
    pub kind: String,
    /// `<Default>`, trimmed.
    pub default: String,
    /// Each `<Option>`: its `Value` attribute, trimmed, and its `Name`.
    pub values: Vec<(String, String)>,
}

/// A `<ModFolder>` or a `<Conditional>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// The `Folder` attribute, as written.
    pub path: String,
    /// A `<Conditional>` rather than a `<ModFolder>`.
    pub conditional: bool,
    /// What its `ActiveWhen` says: the `<ActiveWhen>` element's condition,
    /// else the attribute's expression; none when it has neither.
    pub active_when: Option<Condition>,
    /// A `<Conditional>`'s conditions, by the `ApplyTo` attribute, the last
    /// the manifest writes for each (compared without case).
    pub conditions: Vec<(String, Condition)>,
}

/// A condition element, or an `ActiveWhen` expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Condition {
    /// `<And>`: every child holds.
    All(Vec<Condition>),
    /// `<Or>`: any child holds.
    Any(Vec<Condition>),
    /// `<Not>`: its first child does not hold.
    Not(Box<Condition>),
    /// `<Option>`, or the `ActiveWhen` attribute: one comparison over the
    /// mod's options, as written.
    Option(String),
    /// `<GameLanguage>`: whether the English release is of the language it
    /// names.
    Language(bool),
    /// `<RuntimeVar>`: a test of the running game's state, by its `Var`.
    RuntimeVar(String),
    /// What 7th Heaven cannot read either: an element of another name, or
    /// one missing its child.
    Unknown(String),
}

impl Condition {
    /// The `Var` of the first `<RuntimeVar>` in it, if any.
    pub fn live(&self) -> Option<&str> {
        match self {
            Condition::All(children) | Condition::Any(children) => {
                children.iter().find_map(Condition::live)
            }
            Condition::Not(child) => child.live(),
            Condition::RuntimeVar(var) => Some(var),
            Condition::Option(_) | Condition::Language(_) | Condition::Unknown(_) => None,
        }
    }
}

/// Reads `mod.xml`'s bytes: UTF-8, or UTF-16 with its byte order mark.
pub fn parse(bytes: &[u8]) -> Result<Manifest, Error> {
    let text = decode(bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(text, options)
        .map_err(|error| Error::Xml(error.to_string()))?;
    let root = doc.root_element();
    if root.tag_name().name() != "ModInfo" {
        return Err(Error::Root(root.tag_name().name().to_string()));
    }
    let mut manifest = Manifest::default();
    let (mut id, mut name, mut preview) = (None, None, None);
    let mut languages = Vec::new();
    for node in elements(root) {
        match node.tag_name().name() {
            "ID" => {
                id.get_or_insert_with(|| inner_text(node).trim().to_string());
            }
            "Name" => {
                name.get_or_insert_with(|| inner_text(node).trim().to_string());
            }
            "PreviewFile" => {
                preview.get_or_insert_with(|| inner_text(node).trim().to_string());
            }
            "Version" => {
                manifest
                    .version
                    .get_or_insert_with(|| inner_text(node).trim().replace(',', "."));
            }
            "GameLanguage" => languages.push(inner_text(node)),
            "Author" | "Category" | "Description" | "ReleaseNotes" | "ReleaseDate" | "Link"
            | "DonationLink" => {}
            "ModFolder" | "Conditional" => manifest.folders.push(folder(node)),
            "ConfigOption" => manifest
                .options
                .push(config_option(node, &mut manifest.previews)),
            "LoadLibrary" => manifest.notes.push(format!(
                "LoadLibrary {}: native code is not loaded",
                inner_text(node).trim()
            )),
            "LoadAssembly" => manifest.notes.push(format!(
                "LoadAssembly {}: .NET code is not loaded",
                inner_text(node).trim()
            )),
            "LoadPlugin" => manifest.notes.push(format!(
                "LoadPlugin {}: 7th Heaven plugins are not loaded",
                inner_text(node).trim()
            )),
            "LoadPrograms" => {
                for program in elements(node) {
                    let path = child_text(program, "PathToProgram");
                    manifest
                        .notes
                        .push(format!("LoadProgram {path}: programs are not run"));
                }
            }
            "FFNxConfig" => manifest.ffnx.extend(elements(node).map(ffnx_setting)),
            "Variable" => manifest.notes.push(variable(node)),
            // 7th Heaven's own editor writes an empty `<Variables />`; its
            // reader takes `/ModInfo/Variable` alone.
            "Variables" => {
                for child in elements(node) {
                    manifest.notes.push(variable(child));
                }
            }
            "Compatibility" => compatibility(node, &mut manifest),
            "OrderConstraints" => order_constraints(node, &mut manifest),
            other => manifest
                .notes
                .push(format!("manifest element <{other}> is not read")),
        }
    }
    let made_for = languages.join(",");
    if !languages.is_empty() && !made_for.split(',').any(is_english) {
        manifest.notes.push(format!(
            "it is made for the game in another language ({made_for}), and 7th Heaven does not \
             load it in the English one"
        ));
    }
    manifest.id = id.unwrap_or_default();
    manifest.name = name.unwrap_or_default();
    manifest.previews.extend(preview.filter(|p| !p.is_empty()));
    Ok(manifest)
}

/// The text of `bytes`: UTF-16 after its byte order mark, else UTF-8, lossy
/// either way, so one bad byte in an author's name does not lose the mod.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = rest.as_chunks::<2>().0.iter().map(|pair| unit(*pair));
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// The element children of `node`.
fn elements<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(Node::is_element)
}

/// The first element child of `node` named `name`, with case.
fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    elements(node).find(|n| n.tag_name().name() == name)
}

/// The trimmed text of `node`'s first child named `name`, or nothing.
fn child_text(node: Node<'_, '_>, name: &str) -> String {
    child(node, name)
        .map(|n| inner_text(n).trim().to_string())
        .unwrap_or_default()
}

/// Every text under `node`, in document order (`XmlNode.InnerText`).
fn inner_text(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect()
}

/// An attribute's value, or nothing.
fn attr<'a>(node: Node<'a, '_>, name: &str) -> &'a str {
    node.attribute(name).unwrap_or("")
}

/// A `<ModFolder>` or `<Conditional>`, as `ModFolder` and
/// `ConditionalFolder` read one.
fn folder(node: Node<'_, '_>) -> Folder {
    let conditional = node.tag_name().name() == "Conditional";
    // `ActiveWhen.Parse`: the element's first child, else the attribute.
    let active_when = match child(node, "ActiveWhen") {
        Some(element) => Some(match elements(element).next() {
            Some(first) => when_condition(first, 0),
            None => Condition::Unknown("an empty <ActiveWhen>".into()),
        }),
        None => node
            .attribute("ActiveWhen")
            .map(|text| Condition::Option(text.to_string())),
    };
    let mut conditions: Vec<(String, Condition)> = Vec::new();
    if conditional {
        for n in elements(node).filter(|n| !n.tag_name().name().eq_ignore_ascii_case("ActiveWhen"))
        {
            let apply_to = attr(n, "ApplyTo").to_string();
            conditions.retain(|(key, _)| !key.eq_ignore_ascii_case(&apply_to));
            conditions.push((apply_to, runtime_condition(n, 0)));
        }
    }
    Folder {
        path: attr(node, "Folder").to_string(),
        conditional,
        active_when,
        conditions,
    }
}

/// An `ActiveWhen` element's condition: `And`, `Or`, `Not` or `Option`,
/// named without case.
fn when_condition(node: Node<'_, '_>, depth: usize) -> Condition {
    if depth >= MAX_DEPTH {
        return Condition::Unknown(format!("conditions nested past {MAX_DEPTH}"));
    }
    let children = || {
        elements(node)
            .map(|c| when_condition(c, depth + 1))
            .collect()
    };
    let name = node.tag_name().name();
    match name.to_ascii_lowercase().as_str() {
        "and" => Condition::All(children()),
        "or" => Condition::Any(children()),
        "not" => match elements(node).next() {
            Some(first) => Condition::Not(Box::new(when_condition(first, depth + 1))),
            None => Condition::Unknown("a <Not> with no condition".into()),
        },
        "option" => Condition::Option(inner_text(node)),
        "gamelanguage" => Condition::Language(is_english(&inner_text(node))),
        _ => Condition::Unknown(format!("<{name}>")),
    }
}

/// A `<Conditional>`'s condition: `And`, `Or`, `Not` or `RuntimeVar`, named
/// without case.
fn runtime_condition(node: Node<'_, '_>, depth: usize) -> Condition {
    if depth >= MAX_DEPTH {
        return Condition::Unknown(format!("conditions nested past {MAX_DEPTH}"));
    }
    let children = || {
        elements(node)
            .map(|c| runtime_condition(c, depth + 1))
            .collect()
    };
    let name = node.tag_name().name();
    match name.to_ascii_lowercase().as_str() {
        "and" => Condition::All(children()),
        "or" => Condition::Any(children()),
        "not" => match elements(node).next() {
            Some(first) => Condition::Not(Box::new(runtime_condition(first, depth + 1))),
            None => Condition::Unknown("a <Not> with no condition".into()),
        },
        "runtimevar" => Condition::RuntimeVar(attr(node, "Var").to_string()),
        _ => Condition::Unknown(format!("<{name}>")),
    }
}

/// Whether a `<GameLanguage>` counts the English release in, the one language
/// files follow (the game file).
/// https://github.com/tsunamods-codes/7th-Heaven/blob/master/AppCore/LaunchSettings.cs
fn is_english(language: &str) -> bool {
    let language = language.trim();
    ["en", "any", "*"]
        .iter()
        .any(|own| language.eq_ignore_ascii_case(own))
}

/// A `<ConfigOption>`, adding its values' preview files to `previews`.
fn config_option(node: Node<'_, '_>, previews: &mut Vec<String>) -> ConfigOption {
    let mut values = Vec::new();
    for value in elements(node).filter(|n| n.tag_name().name() == "Option") {
        values.push((
            attr(value, "Value").trim().to_string(),
            attr(value, "Name").to_string(),
        ));
        for preview in [attr(value, "PreviewFile"), attr(value, "PreviewAudio")] {
            if !preview.trim().is_empty() {
                previews.push(preview.trim().to_string());
            }
        }
    }
    ConfigOption {
        id: child_text(node, "ID"),
        name: child_text(node, "Name"),
        kind: child_text(node, "Type"),
        default: child_text(node, "Default"),
        values,
    }
}

/// One `<FFNxConfig>` child, as `ModInfo` reads it: several child elements
/// are a list, anything else one value.
fn ffnx_setting(setting: Node<'_, '_>) -> FfnxSetting {
    let items: Vec<Node> = elements(setting).collect();
    let value = match items.len() {
        0 | 1 => FfnxValue::One(inner_text(setting).trim().to_string()),
        _ => FfnxValue::List(
            items
                .iter()
                .map(|n| inner_text(*n).trim().to_string())
                .collect(),
        ),
    };
    FfnxSetting {
        key: setting.tag_name().name().to_string(),
        value,
        when: setting
            .attributes()
            .map(|a| (a.name().to_string(), a.value().trim().to_string()))
            .collect(),
    }
}

/// The note for one `<Variable>`: a name for live game state.
fn variable(node: Node<'_, '_>) -> String {
    format!(
        "Variable {} = {}: live game state is not read",
        attr(node, "Name"),
        inner_text(node).trim()
    )
}

/// What `<Compatibility>` requires and forbids, and the notes for the
/// settings it constrains, which no install contract can say, and for its
/// order constraints, which 7th Heaven reads only under `<ModInfo>`.
fn compatibility(node: Node<'_, '_>, manifest: &mut Manifest) {
    for rule in elements(node) {
        match rule.tag_name().name() {
            "Require" => manifest.requires.push(compat_entry(rule)),
            "Forbid" => manifest.forbids.push(compat_entry(rule)),
            "Setting" => manifest.notes.push(setting(rule)),
            "OrderConstraints" => {
                for hint in elements(rule) {
                    manifest.notes.push(format!(
                        "Compatibility OrderConstraints <{}> {}: not read, as 7th Heaven reads \
                         order constraints only under ModInfo",
                        hint.tag_name().name(),
                        inner_text(hint).trim()
                    ));
                }
            }
            name => manifest
                .notes
                .push(format!("Compatibility element <{name}> is not read")),
        }
    }
}

/// One `<Require>` or `<Forbid>`.
fn compat_entry(node: Node<'_, '_>) -> CompatEntry {
    CompatEntry {
        mod_id: attr(node, "ModID").trim().to_string(),
        description: inner_text(node).trim().to_string(),
        versions: node
            .attribute("Versions")
            .map(|list| list.split(',').map(|v| v.trim().to_string()).collect()),
    }
}

/// The note for one `<Compatibility><Setting>`.
fn setting(node: Node<'_, '_>) -> String {
    let mut rule = String::from("Compatibility Setting: ");
    let mine = child_text(node, "MyID");
    if !mine.is_empty() {
        rule.push_str(&format!("while {mine} = {}, ", child_text(node, "MyValue")));
    }
    rule.push_str(&format!(
        "mod {}'s {}",
        child_text(node, "ModID"),
        child_text(node, "TheirID")
    ));
    let require = child_text(node, "Require");
    if !require.is_empty() {
        rule.push_str(&format!(" must be {require}"));
    }
    let forbid: Vec<String> = elements(node)
        .filter(|n| n.tag_name().name() == "Forbid")
        .map(|n| inner_text(n).trim().to_string())
        .collect();
    if !forbid.is_empty() {
        rule.push_str(&format!(" must not be {}", forbid.join(" or ")));
    }
    rule.push_str(": not checked");
    rule
}

/// What `<OrderConstraints>` says: the mods it sits above or below.
fn order_constraints(node: Node<'_, '_>, manifest: &mut Manifest) {
    for rule in elements(node) {
        let id = inner_text(rule).trim().to_string();
        match rule.tag_name().name() {
            "Before" => manifest.before.push(id),
            "After" => manifest.after.push(id),
            name => manifest
                .notes
                .push(format!("OrderConstraints element <{name}> is not read")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A manifest in the shape real ones take, made up.
    const XML: &str = r#"<?xml version="1.0"?>
<ModInfo>
  <ID>00000000-0000-0000-0000-000000000001</ID>
  <Name>  Test Mod  </Name>
  <PreviewFile>7h\logo.png</PreviewFile>
  <ModFolder Folder="cbui" ActiveWhen="ui = 1" />
  <ModFolder Folder="both" ActiveWhen="ui = 0"><ActiveWhen><Not><Option>ui = 1</Option></Not></ActiveWhen></ModFolder>
  <Conditional Folder="NTIcon" ActiveWhen="Spells = 1">
    <And><RuntimeVar Var="Byte:0x914B1A" Values="02"/></And>
    <Or ApplyTo="a.tex"/>
    <or ApplyTo="A.TEX"><RuntimeVar Var="FieldID" Values="1"/></or>
  </Conditional>
  <ConfigOption>
    <Type>List</Type><Default>1</Default><ID> ui </ID><Name>UI</Name>
    <Option Value="0" Name="Off" PreviewFile="7h\off.png"/>
    <Option Value=" 1" Name="On"/>
  </ConfigOption>
  <FFNxConfig><enable_lighting ui="1">true</enable_lighting></FFNxConfig>
  <Version>1,5</Version>
  <Compatibility>
    <Forbid ModID=" 00000000-0000-0000-0000-000000000002">Other</Forbid>
    <Require ModID="00000000-0000-0000-0000-000000000004" Versions="1.2, 1.30"> Base </Require>
    <OrderConstraints><After>00000000-0000-0000-0000-000000000003</After></OrderConstraints>
  </Compatibility>
  <Variables />
  <GameLanguage>ANY</GameLanguage>
</ModInfo>"#;

    #[test]
    fn a_manifest_gives_up_its_folders_options_and_notes() {
        let manifest = parse(XML.as_bytes()).expect("parses");
        assert_eq!(manifest.name, "Test Mod");
        assert_eq!(manifest.previews, ["7h\\off.png", "7h\\logo.png"]);
        assert_eq!(manifest.options[0].id, "ui");
        assert_eq!(manifest.options[0].values[1], ("1".into(), "On".into()));
        let [cbui, both, icon] = &manifest.folders[..] else {
            panic!("three folders")
        };
        assert_eq!(cbui.active_when, Some(Condition::Option("ui = 1".into())));
        // The element replaces the attribute, as `ActiveWhen.Parse` reads it.
        let not = Condition::Not(Box::new(Condition::Option("ui = 1".into())));
        assert_eq!(both.active_when, Some(not));
        assert!(icon.conditional);
        // One condition per `ApplyTo`, the last written, without case.
        assert_eq!(icon.conditions.len(), 2);
        assert_eq!(icon.conditions[1].0, "A.TEX");
        assert_eq!(icon.conditions[0].1.live(), Some("Byte:0x914B1A"));
        assert_eq!(
            manifest.ffnx,
            [FfnxSetting {
                key: "enable_lighting".into(),
                value: FfnxValue::One("true".into()),
                when: vec![("ui".into(), "1".into())],
            }]
        );
        assert_eq!(manifest.version.as_deref(), Some("1.5"));
        assert_eq!(
            manifest.requires,
            [CompatEntry {
                mod_id: "00000000-0000-0000-0000-000000000004".into(),
                description: "Base".into(),
                versions: Some(vec!["1.2".into(), "1.30".into()]),
            }]
        );
        assert_eq!(manifest.forbids[0].versions, None);
        // 7th Heaven reads order constraints only under `<ModInfo>`.
        assert!(manifest.after.is_empty());
        assert_eq!(manifest.notes.len(), 1, "{:#?}", manifest.notes);
        assert!(manifest.notes[0].contains("<After> 00000000-0000-0000-0000-000000000003"));
    }

    #[test]
    fn what_is_not_a_manifest_is_an_error() {
        assert!(matches!(parse(b"<ModInfo>"), Err(Error::Xml(_))));
        assert_eq!(parse(b"<html/>"), Err(Error::Root("html".into())));
        let utf16: Vec<u8> = [0xff, 0xfe]
            .into_iter()
            .chain(
                "<ModInfo><Name>x</Name></ModInfo>"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes),
            )
            .collect();
        assert_eq!(parse(&utf16).expect("UTF-16 reads").name, "x");
    }
}
