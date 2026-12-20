//! `PlayerProfiles/Public/modsettings.lsx`: the game's load order.
//!
//! Since Patch 7 the game reads one list, `Mods`, of `ModuleShortDesc`
//! entries in load order, the base module (GustavDev, or GustavX since
//! Patch 8) first; `ModOrder` is gone, UUIDs are typed `guid`, and every
//! entry carries a `PublishHandle`. Older files (header version below 4.7)
//! also carry `ModOrder`; the renderer keeps writing that layout for them.
//! Sources in NOTES.md.

use crate::bg3pak::lsx::{self, Element};
use crate::bg3pak::meta::{ModMeta, version64};
use crate::bg3pak::{Error, Result};

const GUSTAVX_UUID: &str = "cb555efe-2d9e-131f-8195-a89329d218ea";
const GUSTAVDEV_UUID: &str = "28ac9ce2-2aba-8cda-b3b5-6e922f71b6b8";
/// The header of a fresh file: BG3ModManager's template since hotfix 30.
const FRESH_VERSION: [(&str, &str); 4] = [
    ("major", "4"),
    ("minor", "8"),
    ("revision", "0"),
    ("build", "100"),
];
/// Headers below this are pre-Patch 7 files, which keep `ModOrder`.
const PATCH7_VERSION: (u32, u32) = (4, 7);

/// The game's base module, the first entry of `Mods`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BaseModule {
    /// The main campaign since Patch 8.
    #[default]
    GustavX,
    /// The main campaign up to Patch 7.
    GustavDev,
}

impl BaseModule {
    /// The entry written when the prior file has no base module.
    pub fn entry(self) -> ModMeta {
        let (uuid, folder, version) = match self {
            // Version64: BG3ModManager's IgnoredMods.json.
            BaseModule::GustavX => (GUSTAVX_UUID, "GustavX", 145241946983074840),
            // Version64: the Patch 7 file in the Nexus Mods App's BG3 notes.
            BaseModule::GustavDev => (GUSTAVDEV_UUID, "GustavDev", 36028797018963968),
        };
        ModMeta {
            uuid: uuid.into(),
            folder: folder.into(),
            name: folder.into(),
            version64: Some(version),
            publish_handle: Some(0),
            md5: Some(String::new()),
            dependencies: Vec::new(),
        }
    }
}

fn is_base_uuid(uuid: &str) -> bool {
    let uuid = uuid.trim();
    uuid.eq_ignore_ascii_case(GUSTAVX_UUID) || uuid.eq_ignore_ascii_case(GUSTAVDEV_UUID)
}

/// [`render_modsettings_with`] with GustavX as the base module when the
/// prior file names none.
pub fn render_modsettings(prior: Option<&[u8]>, mods: &[ModMeta]) -> Result<Vec<u8>> {
    render_modsettings_with(prior, mods, BaseModule::GustavX)
}

/// Writes modsettings.lsx with `mods` in load order after the base module.
///
/// From `prior` it keeps everything but the mod list: the header
/// (`<version>` with all its attributes), the base module entry exactly as
/// the game wrote it, and any other node. Without a prior file (or an empty
/// one) it starts from a fresh Patch 8 file with `fallback_base`. A mod
/// equal to the base module is skipped; the same UUID twice is an error.
pub fn render_modsettings_with(
    prior: Option<&[u8]>,
    mods: &[ModMeta],
    fallback_base: BaseModule,
) -> Result<Vec<u8>> {
    let mut doc = match prior {
        Some(bytes) if !bytes.iter().all(u8::is_ascii_whitespace) => {
            lsx::parse(&String::from_utf8_lossy(bytes))?
        }
        _ => fresh(),
    };
    if doc.name != "save" {
        return Err(Error::ModSettings(format!(
            "root is <{}>, not <save>",
            doc.name
        )));
    }
    let legacy = is_legacy(&doc);
    let nodes = root_nodes_mut(&mut doc)?;

    let mods_at = nodes.iter().position(|n| n.is_node("Mods"));
    let base = mods_at
        .and_then(|i| {
            nodes[i].child_nodes().find(|n| {
                n.is_node("ModuleShortDesc") && n.lsx_attr("UUID").is_some_and(is_base_uuid)
            })
        })
        .cloned()
        .unwrap_or_else(|| short_desc(&fallback_base.entry(), legacy));
    let base_uuid = base.lsx_attr("UUID").unwrap_or_default().trim().to_owned();

    let mut seen = vec![base_uuid.to_ascii_lowercase()];
    let mut descs = vec![base];
    let mut order = vec![module(&base_uuid)];
    for m in mods {
        let uuid = m.uuid.trim();
        if uuid.is_empty() {
            return Err(Error::InvalidModule(format!("{:?} has no UUID", m.name)));
        }
        if m.folder.trim().is_empty() {
            return Err(Error::InvalidModule(format!("{uuid} has no Folder")));
        }
        if uuid.eq_ignore_ascii_case(&base_uuid) {
            continue;
        }
        let key = uuid.to_ascii_lowercase();
        if seen.contains(&key) {
            return Err(Error::InvalidModule(format!("{uuid} is listed twice")));
        }
        seen.push(key);
        descs.push(short_desc(m, legacy));
        order.push(module(uuid));
    }

    let mods_at = match mods_at {
        Some(i) => {
            nodes[i].children = vec![children(descs)];
            i
        }
        None => {
            nodes.push(node("Mods", vec![children(descs)]));
            nodes.len() - 1
        }
    };
    let order_at = nodes.iter().position(|n| n.is_node("ModOrder"));
    match (legacy, order_at) {
        (true, Some(i)) => nodes[i].children = vec![children(order)],
        (true, None) => nodes.insert(mods_at, node("ModOrder", vec![children(order)])),
        (false, Some(i)) => {
            nodes.remove(i);
        }
        (false, None) => {}
    }
    Ok(lsx::write_document(&doc).into_bytes())
}

/// Reads the `Mods` list of a modsettings.lsx, base module included, in
/// order. Dependencies are not part of the file and come back empty.
pub fn read_modsettings(bytes: &[u8]) -> Result<Vec<ModMeta>> {
    let mut doc = lsx::parse(&String::from_utf8_lossy(bytes))?;
    if doc.name != "save" {
        return Err(Error::ModSettings(format!(
            "root is <{}>, not <save>",
            doc.name
        )));
    }
    let nodes = root_nodes_mut(&mut doc)?;
    let Some(mods) = nodes.iter().find(|n| n.is_node("Mods")) else {
        return Ok(Vec::new());
    };
    Ok(mods
        .child_nodes()
        .filter(|n| n.is_node("ModuleShortDesc"))
        .map(|n| ModMeta {
            uuid: n.lsx_attr("UUID").unwrap_or_default().trim().to_owned(),
            folder: n.lsx_attr("Folder").unwrap_or_default().to_owned(),
            name: n.lsx_attr("Name").unwrap_or_default().to_owned(),
            version64: version64(n),
            publish_handle: n
                .lsx_attr("PublishHandle")
                .and_then(|v| v.trim().parse().ok()),
            md5: n.lsx_attr("MD5").map(str::to_owned),
            dependencies: Vec::new(),
        })
        .collect())
}

fn fresh() -> Element {
    let mut save = Element::new("save", &[]);
    save.children.push(Element::new("version", &FRESH_VERSION));
    let mut region = Element::new("region", &[("id", "ModuleSettings")]);
    region
        .children
        .push(node("root", vec![Element::new("children", &[])]));
    save.children.push(region);
    save
}

fn is_legacy(save: &Element) -> bool {
    let Some(version) = save.children.iter().find(|e| e.name == "version") else {
        return false;
    };
    let part = |k| version.attr(k).and_then(|v| v.trim().parse::<u32>().ok());
    match (part("major"), part("minor")) {
        (Some(major), Some(minor)) => (major, minor) < PATCH7_VERSION,
        _ => false,
    }
}

/// The nodes under `region[ModuleSettings] > node[root] > children`.
fn root_nodes_mut(save: &mut Element) -> Result<&mut Vec<Element>> {
    let region = save
        .children
        .iter_mut()
        .find(|e| e.name == "region" && e.attr("id") == Some("ModuleSettings"))
        .ok_or_else(|| Error::ModSettings("no ModuleSettings region".into()))?;
    let root = region
        .children
        .iter_mut()
        .find(|e| e.is_node("root"))
        .ok_or_else(|| Error::ModSettings("no root node".into()))?;
    let at = match root.children.iter().position(|c| c.name == "children") {
        Some(at) => at,
        None => {
            root.children.push(Element::new("children", &[]));
            root.children.len() - 1
        }
    };
    Ok(&mut root.children[at].children)
}

fn node(id: &str, children: Vec<Element>) -> Element {
    let mut n = Element::new("node", &[("id", id)]);
    n.children = children;
    n
}

fn children(nodes: Vec<Element>) -> Element {
    let mut c = Element::new("children", &[]);
    c.children = nodes;
    c
}

fn attribute(id: &str, ty: &str, value: &str) -> Element {
    Element::new("attribute", &[("id", id), ("type", ty), ("value", value)])
}

/// A `Mods` entry: Patch 7's attributes, in the game's order; a legacy file
/// has no PublishHandle and types UUID as FixedString.
fn short_desc(m: &ModMeta, legacy: bool) -> Element {
    let mut attrs = vec![
        attribute("Folder", "LSString", &m.folder),
        attribute("MD5", "LSString", m.md5.as_deref().unwrap_or("")),
        attribute("Name", "LSString", &m.name),
    ];
    if !legacy {
        attrs.push(attribute(
            "PublishHandle",
            "uint64",
            &m.publish_handle.unwrap_or(0).to_string(),
        ));
    }
    attrs.push(attribute(
        "UUID",
        if legacy { "FixedString" } else { "guid" },
        m.uuid.trim(),
    ));
    attrs.push(attribute(
        "Version64",
        "int64",
        &m.version64.unwrap_or(0).to_string(),
    ));
    let mut n = Element::new("node", &[("id", "ModuleShortDesc")]);
    n.children = attrs;
    n
}

/// A legacy `ModOrder` entry.
fn module(uuid: &str) -> Element {
    let mut n = Element::new("node", &[("id", "Module")]);
    n.children = vec![attribute("UUID", "FixedString", uuid)];
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(uuid: &str, folder: &str, name: &str, version: i64) -> ModMeta {
        ModMeta {
            uuid: uuid.into(),
            folder: folder.into(),
            name: name.into(),
            version64: Some(version),
            publish_handle: None,
            md5: None,
            dependencies: vec![crate::bg3pak::Dependency {
                uuid: "dep".into(),
                ..Default::default()
            }],
        }
    }

    fn a() -> ModMeta {
        m(
            "26922ba9-6018-5252-075d-7ff2ba6ed879",
            "ImpUI",
            "ImpUI (ImprovedUI)",
            1,
        )
    }

    fn b() -> ModMeta {
        let mut b = m(
            "755a8a72-407f-4f0d-9a33-274ac0f0b53d",
            "BG3MCM",
            "Mod \"Config\" <Menu> & Co",
            38280596832649216,
        );
        b.publish_handle = Some(42);
        b.md5 = Some("0f13".into());
        b
    }

    /// What read_modsettings gives back for a rendered mod.
    fn listed(mut x: ModMeta) -> ModMeta {
        x.dependencies.clear();
        x.publish_handle.get_or_insert(0);
        x.md5.get_or_insert_with(String::new);
        x
    }

    /// A Patch 7 file as the game writes it (Nexus Mods App notes).
    const PATCH7: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<save>
    <version major="4" minor="7" revision="1" build="200" lslib_meta="v1"/>
    <region id="ModuleSettings">
        <node id="root">
            <children>
                <node id="Mods">
                    <children>
                        <node id="ModuleShortDesc">
                            <attribute id="Folder" type="LSString" value="GustavDev"/>
                            <attribute id="MD5" type="LSString" value="d41d"/>
                            <attribute id="Name" type="LSString" value="GustavDev"/>
                            <attribute id="PublishHandle" type="uint64" value="0"/>
                            <attribute id="UUID" type="guid" value="28ac9ce2-2aba-8cda-b3b5-6e922f71b6b8"/>
                            <attribute id="Version64" type="int64" value="36028797018963968"/>
                        </node>
                        <node id="ModuleShortDesc">
                            <attribute id="Folder" type="LSString" value="Stale"/>
                            <attribute id="UUID" type="guid" value="00000000-0000-0000-0000-00000000dead"/>
                        </node>
                    </children>
                </node>
                <node id="Extra"><attribute id="Keep" type="bool" value="True"/></node>
            </children>
        </node>
    </region>
</save>"#;

    /// A pre-Patch 7 file, as BG3ModManager wrote them before Patch 7.
    const LEGACY: &str = r#"<?xml version="1.0" encoding="UTF-8"?><save><version major="4" minor="0" revision="9" build="331"/><region id="ModuleSettings"><node id="root"><children><node id="ModOrder"><children><node id="Module"><attribute id="UUID" value="00000000-0000-0000-0000-00000000dead" type="FixedString"/></node></children></node><node id="Mods"><children><node id="ModuleShortDesc"><attribute id="Folder" value="GustavDev" type="LSString"/><attribute id="MD5" value="" type="LSString"/><attribute id="Name" value="GustavDev" type="LSString"/><attribute id="UUID" value="28ac9ce2-2aba-8cda-b3b5-6e922f71b6b8" type="FixedString" /><attribute id="Version64" value="36028797018963968" type="int64"/></node></children></node></children></node></region></save>"#;

    #[test]
    fn fresh_file_lists_gustavx_then_the_mods() {
        let out = render_modsettings(None, &[a(), b()]).unwrap();
        let text = String::from_utf8(out.clone()).unwrap();
        assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<save>\n    <version major=\"4\" minor=\"8\" revision=\"0\" build=\"100\"/>"));
        assert!(!text.contains("ModOrder"));
        assert!(text.contains(
            r#"<attribute id="UUID" type="guid" value="755a8a72-407f-4f0d-9a33-274ac0f0b53d"/>"#
        ));
        assert!(text.contains(r#"<attribute id="PublishHandle" type="uint64" value="42"/>"#));
        assert_eq!(
            read_modsettings(&out).unwrap(),
            [
                listed(BaseModule::GustavX.entry()),
                listed(a()),
                listed(b())
            ]
        );
        // Blank prior bytes are no prior.
        assert_eq!(render_modsettings(Some(b"  \n"), &[a(), b()]).unwrap(), out);
        // The game's base module in the mod list is not listed twice.
        let with_base = render_modsettings(None, &[BaseModule::GustavX.entry(), a(), b()]).unwrap();
        assert_eq!(with_base, out);
    }

    #[test]
    fn keeps_the_prior_header_base_and_other_nodes() {
        let out = render_modsettings(Some(PATCH7.as_bytes()), &[b()]).unwrap();
        let text = String::from_utf8(out.clone()).unwrap();
        assert!(text.contains(
            r#"<version major="4" minor="7" revision="1" build="200" lslib_meta="v1"/>"#
        ));
        assert!(text.contains(r#"<attribute id="Keep" type="bool" value="True"/>"#));
        assert!(!text.contains("Stale"));
        let listed_mods = read_modsettings(&out).unwrap();
        let mut gustav = listed(BaseModule::GustavDev.entry());
        gustav.md5 = Some("d41d".into());
        assert_eq!(listed_mods, [gustav, listed(b())]);
        // Rendering over its own output changes nothing.
        assert_eq!(render_modsettings(Some(&out), &[b()]).unwrap(), out);
        // An empty order leaves only the base module.
        let empty = render_modsettings(Some(&out), &[]).unwrap();
        assert_eq!(read_modsettings(&empty).unwrap().len(), 1);
    }

    #[test]
    fn legacy_files_keep_mod_order() {
        let out = render_modsettings(Some(LEGACY.as_bytes()), &[a(), b()]).unwrap();
        let text = String::from_utf8(out.clone()).unwrap();
        let order_at = text.find(r#"<node id="ModOrder">"#).unwrap();
        assert!(order_at < text.find(r#"<node id="Mods">"#).unwrap());
        assert!(!text.contains("PublishHandle"));
        assert!(!text.contains("dead"));
        let doc = lsx::parse(&text).unwrap();
        let mod_order = doc.find(&|e| e.is_node("ModOrder")).unwrap();
        let order: Vec<_> = mod_order
            .child_nodes()
            .filter_map(|n| n.lsx_attr("UUID"))
            .collect();
        assert_eq!(
            order,
            ["28ac9ce2-2aba-8cda-b3b5-6e922f71b6b8", &a().uuid, &b().uuid]
        );
        assert!(text.contains(r#"<attribute id="UUID" type="FixedString" value="755a8a72-407f-4f0d-9a33-274ac0f0b53d"/>"#));
        assert_eq!(read_modsettings(&out).unwrap().len(), 3);
        assert_eq!(render_modsettings(Some(&out), &[a(), b()]).unwrap(), out);
    }

    #[test]
    fn patch7_files_drop_a_stale_mod_order() {
        let stale = PATCH7.replace(
            r#"<node id="Extra">"#,
            r#"<node id="ModOrder"><children/></node><node id="Extra">"#,
        );
        let out = render_modsettings(Some(stale.as_bytes()), &[a()]).unwrap();
        assert!(!String::from_utf8(out).unwrap().contains("ModOrder"));
    }

    #[test]
    fn fallback_base_and_missing_mods_node() {
        let no_mods = r#"<save><version major="4" minor="7" revision="1" build="3"/><region id="ModuleSettings"><node id="root"/></region></save>"#;
        let out = render_modsettings_with(Some(no_mods.as_bytes()), &[a()], BaseModule::GustavDev)
            .unwrap();
        let listed_mods = read_modsettings(&out).unwrap();
        assert_eq!(
            listed_mods,
            [listed(BaseModule::GustavDev.entry()), listed(a())]
        );
    }

    #[test]
    fn refuses_bad_input() {
        let dup = render_modsettings(None, &[a(), a()]).unwrap_err();
        assert!(matches!(dup, Error::InvalidModule(_)));
        let mut no_uuid = a();
        no_uuid.uuid = " ".into();
        assert!(matches!(
            render_modsettings(None, &[no_uuid]),
            Err(Error::InvalidModule(_))
        ));
        let mut no_folder = a();
        no_folder.folder.clear();
        assert!(matches!(
            render_modsettings(None, &[no_folder]),
            Err(Error::InvalidModule(_))
        ));
        assert!(matches!(
            render_modsettings(Some(b"<save><region"), &[]),
            Err(Error::Xml(_))
        ));
        assert!(matches!(
            render_modsettings(Some(b"<save/>"), &[]),
            Err(Error::ModSettings(_))
        ));
        assert!(matches!(
            render_modsettings(Some(b"<config/>"), &[]),
            Err(Error::ModSettings(_))
        ));
    }
}
