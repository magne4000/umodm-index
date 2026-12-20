//! A mod's `meta.lsx`: its module info and dependencies.

use crate::bg3pak::lsx::{self, Element};
use crate::bg3pak::{Error, Result};

/// A module as the game knows it: from a pak's meta.lsx, or an entry of
/// modsettings.lsx.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModMeta {
    /// `UUID`: the module's identity.
    pub uuid: String,
    /// `Folder`: the module's directory under `Mods/` and `Public/`. When a
    /// meta.lsx has none, the directory it was found in.
    pub folder: String,
    /// `Name`, empty when absent.
    pub name: String,
    /// `Version64`, or the 32-bit `Version` converted to the 64-bit packing;
    /// `None` when neither is present or parses.
    pub version64: Option<i64>,
    /// `PublishHandle` (mod.io), when present.
    pub publish_handle: Option<u64>,
    /// `MD5`, when present (often empty).
    pub md5: Option<String>,
    /// The `ModuleShortDesc` entries of the `Dependencies` node, in order.
    pub dependencies: Vec<Dependency>,
}

/// A module a mod depends on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Dependency {
    pub uuid: String,
    pub folder: Option<String>,
    pub name: Option<String>,
    /// The version the dependent mod was built against, packed as `Version64`.
    pub version64: Option<i64>,
}

/// Larian's own modules: `(UUID, Folder)`, from BG3ModManager's
/// `IgnoredMods.json` (NOTES.md). A dependency on one of these is a
/// dependency on the game, not on a mod.
pub const LARIAN_MODULES: &[(&str, &str)] = &[
    ("991c9c7a-fb80-40cb-8f0d-b92d4e80e9b1", "Gustav"),
    ("28ac9ce2-2aba-8cda-b3b5-6e922f71b6b8", "GustavDev"),
    ("cb555efe-2d9e-131f-8195-a89329d218ea", "GustavX"),
    ("ed539163-bb70-431b-96a7-f5b2eda5376b", "Shared"),
    ("3d0c5ff8-c95d-c907-ff3e-34b204f1c630", "SharedDev"),
    ("9dff4c3b-fda7-43de-a763-ce1383039999", "Engine"),
    ("e842840a-2449-588c-b0c4-22122cfce31b", "DiceSet_01"),
    ("b176a0ac-d79f-ed9d-5a87-5c2c80874e10", "DiceSet_02"),
    ("e0a4d990-7b9b-8fa9-d7c6-04017c6cf5b1", "DiceSet_03"),
    ("77a2155f-4b35-4f0c-e7ff-4338f91426a4", "DiceSet_04"),
    ("6efc8f44-cc2a-0273-d4b1-681d3faa411b", "DiceSet_05"),
    ("ee4989eb-aab8-968f-8674-812ea2f4bfd7", "DiceSet_06"),
    ("bf19bab4-4908-ef39-9065-ced469c0f877", "DiceSet_07"),
    ("b77b6210-ac50-4cb1-a3d5-5702fb9c744c", "Honour"),
    ("767d0062-d82c-279c-e16b-dfee7fe94cdd", "HonourX"),
    ("ee5a55ff-eb38-0b27-c5b0-f358dc306d34", "ModBrowser"),
    ("630daa32-70f8-3da5-41b9-154fe8410236", "MainUI"),
    ("e1ce736b-52e6-e713-e9e7-e6abbb15a198", "CrossplayUI"),
    ("55ef175c-59e3-b44b-3fb2-8f86acc5d550", "PhotoMode"),
];

/// Whether `uuid` names one of Larian's own modules ([`LARIAN_MODULES`]).
pub fn is_larian_module(uuid: &str) -> bool {
    LARIAN_MODULES
        .iter()
        .any(|(u, _)| u.eq_ignore_ascii_case(uuid.trim()))
}

pub(crate) fn is_larian_folder(folder: &str) -> bool {
    LARIAN_MODULES
        .iter()
        .any(|(_, f)| f.eq_ignore_ascii_case(folder))
}

/// Parses a meta.lsx: the first `ModuleInfo` node, and the first
/// `Dependencies` node's `ModuleShortDesc` entries. `folder` is left empty
/// when the file names none.
pub fn parse_meta_lsx(xml: &[u8]) -> Result<ModMeta> {
    let text = String::from_utf8_lossy(xml);
    let root = lsx::parse(&text)?;
    let info = root
        .find(&|e| e.is_node("ModuleInfo"))
        .ok_or_else(|| Error::Meta("no ModuleInfo node".into()))?;
    let uuid = info.lsx_attr("UUID").unwrap_or("").trim();
    if uuid.is_empty() {
        return Err(Error::Meta("ModuleInfo has no UUID".into()));
    }

    let mut dependencies = Vec::new();
    if let Some(deps) = root.find(&|e| e.is_node("Dependencies")) {
        let mut descs = Vec::new();
        deps.find_all(&|e| e.is_node("ModuleShortDesc"), &mut descs);
        for d in descs {
            let uuid = d.lsx_attr("UUID").unwrap_or("").trim();
            if uuid.is_empty() {
                continue;
            }
            dependencies.push(Dependency {
                uuid: uuid.to_owned(),
                folder: d.lsx_attr("Folder").map(str::to_owned),
                name: d.lsx_attr("Name").map(str::to_owned),
                version64: version64(d),
            });
        }
    }

    Ok(ModMeta {
        uuid: uuid.to_owned(),
        folder: info.lsx_attr("Folder").unwrap_or("").trim().to_owned(),
        name: info.lsx_attr("Name").unwrap_or("").to_owned(),
        version64: version64(info),
        publish_handle: info
            .lsx_attr("PublishHandle")
            .and_then(|v| v.trim().parse().ok()),
        md5: info.lsx_attr("MD5").map(str::to_owned),
        dependencies,
    })
}

/// `Version64`, else the 32-bit `Version` repacked as LSLib's PackedVersion
/// does: 32-bit major:4 minor:4 revision:8 build:16, 64-bit major:7 minor:8
/// revision:16 build:31.
pub(crate) fn version64(node: &Element) -> Option<i64> {
    if let Some(v) = node
        .lsx_attr("Version64")
        .and_then(|v| v.trim().parse::<i64>().ok())
    {
        return Some(v);
    }
    let v32 = node.lsx_attr("Version")?.trim().parse::<i64>().ok()? as u32;
    let (major, minor, revision, build) = (
        (v32 >> 28) & 0x0f,
        (v32 >> 24) & 0x0f,
        (v32 >> 16) & 0xff,
        v32 & 0xffff,
    );
    Some(
        i64::from(major) << 55
            | i64::from(minor) << 47
            | i64::from(revision) << 31
            | i64::from(build),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const META: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<save>
  <version major="4" minor="0" revision="0" build="49" />
  <region id="Config">
    <node id="root">
      <children>
        <node id="Dependencies">
          <children>
            <node id="ModuleShortDesc">
              <attribute id="Folder" type="LSWString" value="VolitionCabinet" />
              <attribute id="MD5" type="LSString" value="" />
              <attribute id="Name" type="FixedString" value="VolitionCabinet" />
              <attribute id="UUID" type="FixedString" value="f97b43be-7398-4ea5-8fe2-be7eb3d4b5ca" />
              <attribute id="Version64" type="int64" value="36028799166447616" />
            </node>
            <node id="ModuleShortDesc">
              <attribute id="Folder" type="LSWString" value="Old" />
              <attribute id="UUID" type="FixedString" value="00000000-0000-0000-0000-000000000001" />
              <attribute id="Version" type="int32" value="268435456" />
            </node>
            <node id="ModuleShortDesc">
              <attribute id="Folder" type="LSWString" value="NoUuid" />
            </node>
          </children>
        </node>
        <node id="ModuleInfo">
          <attribute id="Author" type="LSString" value="A & B <team>" />
          <attribute id="Folder" type="LSString" value="Waypoint" />
          <attribute id="MD5" type="LSString" value="abc" />
          <attribute id="Name" type="FixedString" value="Waypoint &amp; More" />
          <attribute id="PublishHandle" type="uint64" value="12345" />
          <attribute id="UUID" type="FixedString" value="e342ee75-f7c9-4aeb-b6de-403991578337" />
          <attribute id="Version64" type="int64" value="72057598332895232" />
          <children>
            <node id="PublishVersion">
              <attribute id="Version64" type="int64" value="1" />
            </node>
          </children>
        </node>
      </children>
    </node>
  </region>
</save>"#;

    #[test]
    fn reads_module_info_and_dependencies() {
        let m = parse_meta_lsx(META.as_bytes()).unwrap();
        assert_eq!(m.uuid, "e342ee75-f7c9-4aeb-b6de-403991578337");
        assert_eq!(m.folder, "Waypoint");
        assert_eq!(m.name, "Waypoint & More");
        assert_eq!(m.version64, Some(72057598332895232));
        assert_eq!(m.publish_handle, Some(12345));
        assert_eq!(m.md5.as_deref(), Some("abc"));
        let deps: Vec<_> = m
            .dependencies
            .iter()
            .map(|d| (d.uuid.as_str(), d.version64))
            .collect();
        assert_eq!(
            deps,
            [
                (
                    "f97b43be-7398-4ea5-8fe2-be7eb3d4b5ca",
                    Some(36028799166447616)
                ),
                // Version 1.0.0.0 in the 32-bit packing is 1.0.0.0 in Version64.
                ("00000000-0000-0000-0000-000000000001", Some(1 << 55)),
            ]
        );
    }

    #[test]
    fn version_only_meta_is_repacked() {
        // 32-bit 2.3.4.5 -> 64-bit 2.3.4.5
        let v32 = (2u32 << 28) | (3 << 24) | (4 << 16) | 5;
        let xml = format!(
            r#"<save><region id="Config"><node id="root"><children><node id="ModuleInfo">
            <attribute id="UUID" type="FixedString" value="u"/>
            <attribute id="Version" type="int32" value="{v32}"/></node></children></node></region></save>"#
        );
        let m = parse_meta_lsx(xml.as_bytes()).unwrap();
        assert_eq!(m.version64, Some((2 << 55) | (3 << 47) | (4 << 31) | 5));
        assert_eq!(
            (m.folder.as_str(), m.publish_handle, m.md5),
            ("", None, None)
        );
    }

    #[test]
    fn refuses_meta_without_module_info() {
        let err = parse_meta_lsx(b"<save><region id=\"Config\"/></save>").unwrap_err();
        assert!(matches!(err, Error::Meta(_)));
        let no_uuid =
            br#"<save><node id="ModuleInfo"><attribute id="UUID" value=" "/></node></save>"#;
        assert!(matches!(parse_meta_lsx(no_uuid), Err(Error::Meta(_))));
    }

    #[test]
    fn knows_larian_modules() {
        assert!(is_larian_module("CB555EFE-2D9E-131F-8195-A89329D218EA"));
        assert!(!is_larian_module("e342ee75-f7c9-4aeb-b6de-403991578337"));
    }
}
