//! What a mod's `About/About.xml` says of it
//! (https://rimworldwiki.com/wiki/Modding_Tutorials/About.xml).

use roxmltree::{Document, Node};

/// The game's own packageId; each expansion's is this one, a dot and its name.
pub const CORE: &str = "ludeon.rimworld";

/// A mod's `About.xml`. Every packageId is in lowercase, as the game compares
/// them.
#[derive(Debug, Default)]
pub struct About {
    pub id: String,
    pub name: String,
    /// `modVersion`, when it is dotted numbers.
    pub version: Option<String>,
    /// The game's versions its author tried: `1.5`.
    pub supported: Vec<String>,
    pub needs: Vec<Need>,
    pub incompatible: Vec<String>,
    pub after: Vec<String>,
    pub before: Vec<String>,
}

/// A mod another one needs.
#[derive(Debug, PartialEq, Eq)]
pub struct Need {
    /// Its packageId, then those that may stand in for it.
    pub ids: Vec<String>,
    pub name: String,
}

/// `text` without the mark some editors start a file with, UTF-16 included.
pub fn decode(bytes: &[u8]) -> String {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|pair| unit([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// The version mods name a game by: `1.5` of `1.5.4104 rev435`.
pub fn short_version(version: &str) -> Option<String> {
    let mut parts = version.split(['.', ' ']);
    let (major, minor) = (parts.next()?, parts.next()?);
    let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    (number(major) && number(minor)).then(|| format!("{major}.{minor}"))
}

impl About {
    /// Reads an `About.xml` for the game's version `game`, such as `1.5`: a
    /// field of that version's own replaces the general one.
    pub fn read(bytes: &[u8], game: Option<&str>) -> Result<Self, String> {
        let text = decode(bytes);
        let document = Document::parse(&text).map_err(|e| format!("it is not XML ({e})"))?;
        let root = document.root_element();
        let field = |name: &str| child(root, name).map(content).unwrap_or_default();
        // `xByVersion` holds a `v1.5` for each version it speaks of.
        let list = |name: &str| {
            let own = game.and_then(|game| {
                child(
                    child(root, &format!("{name}ByVersion"))?,
                    &format!("v{game}"),
                )
            });
            own.or_else(|| child(root, name))
        };
        let ids = |name: &str| -> Vec<String> {
            list(name)
                .into_iter()
                .flat_map(items)
                .map(|item| content(item).to_lowercase())
                .filter(|id| !id.is_empty())
                .collect()
        };
        let id = field("packageId").to_lowercase();
        if id.is_empty() {
            return Err(
                "it has no packageId: the mod is made for RimWorld 1.0 or older, and later \
                 versions cannot list it"
                    .into(),
            );
        }
        let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
        if !id.chars().all(allowed) || id.ends_with('.') {
            return Err(format!(
                "its packageId {id:?} is not letters, digits and periods"
            ));
        }
        let version = field("modVersion");
        let dotted = version.split('.').all(|part| {
            !part.is_empty() && part.len() < 10 && part.bytes().all(|b| b.is_ascii_digit())
        });
        let needs = list("modDependencies")
            .into_iter()
            .flat_map(items)
            .filter_map(|item| {
                let id = child(item, "packageId").map(content)?.to_lowercase();
                let others = child(item, "alternativePackageIds")
                    .into_iter()
                    .flat_map(items);
                let ids: Vec<String> = std::iter::once(id)
                    .chain(others.map(|other| content(other).to_lowercase()))
                    .filter(|id| !id.is_empty())
                    .collect();
                let name = child(item, "displayName").map(content).unwrap_or_default();
                let name = if name.is_empty() {
                    ids.first()?.clone()
                } else {
                    name
                };
                Some(Need { ids, name })
            })
            .collect();
        let both = |name: &str, forced: &str| {
            let mut all = ids(name);
            all.extend(ids(forced));
            all
        };
        Ok(Self {
            name: field("name"),
            version: dotted.then_some(version),
            supported: child(root, "supportedVersions")
                .into_iter()
                .flat_map(items)
                .map(content)
                .collect(),
            needs,
            incompatible: ids("incompatibleWith"),
            after: both("loadAfter", "forceLoadAfter"),
            before: both("loadBefore", "forceLoadBefore"),
            id,
        })
    }
}

/// The first child element of `node` named `name`, whatever its case, as the
/// game reads its fields.
fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|child| child.is_element() && child.tag_name().name().eq_ignore_ascii_case(name))
}

/// A list's `<li>`s.
fn items<'a, 'i>(node: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(|child| child.has_tag_name("li"))
}

fn content(node: Node<'_, '_>) -> String {
    node.text().unwrap_or_default().trim().to_owned()
}
