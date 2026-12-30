//! What a module's `SubModule.xml` says of it and of the others.
//! https://moddocs.bannerlord.com/bestpractices/module_structure/
//! https://github.com/BUTR/Bannerlord.BLSE#for-modders

use roxmltree::{Document, Node, ParsingOptions};

/// The modules that come with the game or a DLC of it, which no mod is.
const OFFICIAL: [&str; 9] = [
    "native",
    "multiplayer",
    "sandboxcore",
    "sandbox",
    "storymode",
    "custombattle",
    "birthanddeath",
    "fastmode",
    "navaldlc",
];

/// Another module, by its id.
#[derive(Debug, PartialEq, Eq)]
pub struct Other {
    /// As the file writes it.
    pub id: String,
    /// The version it asks for, as umodm reads one.
    pub version: Option<String>,
}

/// A module, less what it says of the game's own.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Module {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    /// Those it does not load without.
    pub needs: Vec<Other>,
    /// Those it does not load beside.
    pub conflicts: Vec<String>,
    /// Those it loads after, when they are there.
    pub after: Vec<String>,
    /// Those it loads before.
    pub before: Vec<String>,
}

impl Module {
    /// Reads a `SubModule.xml`; `None` for one without an id, which the game
    /// passes over.
    pub fn read(bytes: &[u8]) -> Result<Option<Self>, String> {
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let text = String::from_utf8_lossy(bytes);
        let options = ParsingOptions {
            allow_dtd: true,
            ..ParsingOptions::default()
        };
        let document = Document::parse_with_options(&text, options).map_err(|e| e.to_string())?;
        let root = document.root_element();
        let value = |name: &str| child(root, name).and_then(|node| attribute(node, "value"));
        let Some(id) = value("Id").filter(|id| !id.is_empty()) else {
            return Ok(None);
        };
        let mut module = Self {
            name: value("Name").unwrap_or_default(),
            version: value("Version").as_deref().and_then(version),
            id,
            ..Self::default()
        };
        for node in children(root, "DependedModules") {
            if is(node, "Optional") {
                module.after.extend(id_of(node));
            } else {
                // The game's launcher asks for the module, at any version.
                module.need(id_of(node), None);
            }
        }
        for node in children(root, "ModulesToLoadAfterThis") {
            module.before.extend(id_of(node));
        }
        for node in children(root, "IncompatibleModules") {
            module.conflicts.extend(id_of(node));
        }
        for node in children(root, "DependedModuleMetadatas") {
            let other = id_of(node);
            let order = attribute(node, "order").unwrap_or_default();
            if is(node, "incompatible") {
                module.conflicts.extend(other);
            } else if order.eq_ignore_ascii_case("LoadAfterThis") {
                module.before.extend(other);
            } else if is(node, "optional") {
                module.after.extend(other);
            } else {
                let asked = attribute(node, "version");
                module.need(other, asked.as_deref().and_then(version));
            }
        }
        Ok(Some(module))
    }

    /// Adds a module this one needs, or the version one it needs must have.
    fn need(&mut self, id: Option<String>, version: Option<String>) {
        let Some(id) = id else { return };
        let known = self.needs.iter_mut();
        match { known }.find(|other| other.id.eq_ignore_ascii_case(&id)) {
            Some(other) => other.version = version.or(other.version.take()),
            None => self.needs.push(Other { id, version }),
        }
    }
}

/// The module a node names, unless it is the game's.
fn id_of(node: Node<'_, '_>) -> Option<String> {
    let id = attribute(node, "Id")?;
    let own = OFFICIAL.iter().any(|own| id.eq_ignore_ascii_case(own));
    (!id.is_empty() && !own).then_some(id)
}

/// `v1.2.3.4` as umodm reads it, `1.2.3.4`: the letter before it names the
/// branch of a release, and a `*` ends one that stands for several.
fn version(text: &str) -> Option<String> {
    let text = text.trim();
    let text = text
        .strip_prefix(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(text);
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.');
    let numbers = text[..end.unwrap_or(text.len())].trim_end_matches('.');
    let read = !numbers.is_empty() && numbers.split('.').all(|part| !part.is_empty());
    read.then(|| numbers.to_owned())
}

fn is(node: Node<'_, '_>, name: &str) -> bool {
    attribute(node, name).is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

/// An attribute, named without case: `Id` in the game's own elements, `id` in
/// those its players' launchers added.
fn attribute(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.attributes()
        .find(|attribute| attribute.name().eq_ignore_ascii_case(name))
        .map(|attribute| attribute.value().trim().to_owned())
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|child| child.tag_name().name().eq_ignore_ascii_case(name))
}

/// The elements of the list `name`.
fn children<'a, 'i>(node: Node<'a, 'i>, name: &str) -> impl Iterator<Item = Node<'a, 'i>> {
    child(node, name)
        .into_iter()
        .flat_map(|list| list.children().filter(Node::is_element))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_module_names_what_it_needs() {
        let xml = r#"<Module>
            <Id value="My.Mod" /><Name value="My Mod" /><Version value="v1.2.3.*" />
            <DependedModules>
              <DependedModule Id="Native" DependentVersion="v1.4.6" />
              <DependedModule Id="Bannerlord.Harmony" DependentVersion="v2.2.2" />
              <DependedModule Id="Kit" />
              <DependedModule Id="Extra" Optional="true" />
            </DependedModules>
            <ModulesToLoadAfterThis><Module Id="Late" /></ModulesToLoadAfterThis>
            <IncompatibleModules><Module Id="Old" /></IncompatibleModules>
            <DependedModuleMetadatas>
              <DependedModuleMetadata id="Bannerlord.Harmony" order="LoadBeforeThis" version="v2.3.3" />
              <DependedModuleMetadata id="Other" incompatible="true" />
              <DependedModuleMetadata id="Maybe" order="LoadBeforeThis" optional="true" />
              <DependedModuleMetadata id="Later" order="LoadAfterThis" />
            </DependedModuleMetadatas>
          </Module>"#;
        let other = |id: &str, version: Option<&str>| Other {
            id: id.into(),
            version: version.map(Into::into),
        };
        assert_eq!(
            Module::read(xml.as_bytes()).unwrap().unwrap(),
            Module {
                id: "My.Mod".into(),
                name: "My Mod".into(),
                version: Some("1.2.3".into()),
                needs: vec![
                    other("Bannerlord.Harmony", Some("2.3.3")),
                    other("Kit", None)
                ],
                conflicts: vec!["Old".into(), "Other".into()],
                after: vec!["Extra".into(), "Maybe".into()],
                before: vec!["Late".into(), "Later".into()],
            }
        );
        assert_eq!(
            Module::read(b"<Module><Name value='x'/></Module>"),
            Ok(None)
        );
        assert!(Module::read(b"<Module>").is_err());
    }
}
