//! The generator of the format fixtures' paks, `packages/bg3/fixtures/pak/`
//! and `packages/bg3/fixtures/variants/`: made-up mods, built with the
//! tests' LSPK writer ([`crate::bg3pak::testpak`]).
//!
//! The test checks the files hold what this module builds. To rebuild them
//! after a change here, run the crate's tests with `BG3_FIXTURE_WRITE=1`:
//!
//! ```sh
//! BG3_FIXTURE_WRITE=1 cargo test --manifest-path packages/bg3/wasm/Cargo.toml fixture
//! ```
//!
//! then update the fixtures' `expect.toml` to what `compile` returns for
//! their artifacts.

use std::path::{Path, PathBuf};

use crate::bg3pak::Compression;
use crate::bg3pak::testpak::{TestFile, build};
use crate::compile::{self, Value};

/// A dependency of a meta.lsx: its UUID, folder and Version64.
pub(crate) type Dep<'a> = (&'a str, &'a str, i64);

/// A meta.lsx as the game's toolkit writes one: a `ModuleInfo` and its
/// `Dependencies`.
pub(crate) fn meta_lsx(
    uuid: &str,
    folder: &str,
    name: &str,
    version64: i64,
    deps: &[Dep],
) -> String {
    let deps: String = deps
        .iter()
        .map(|(uuid, folder, version64)| {
            format!(
                r#"            <node id="ModuleShortDesc">
              <attribute id="Folder" type="LSString" value="{folder}" />
              <attribute id="MD5" type="LSString" value="" />
              <attribute id="Name" type="LSString" value="{folder}" />
              <attribute id="UUID" type="FixedString" value="{uuid}" />
              <attribute id="Version64" type="int64" value="{version64}" />
            </node>
"#
            )
        })
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<save>
  <version major="4" minor="0" revision="9" build="331" />
  <region id="Config">
    <node id="root">
      <children>
        <node id="Dependencies">
          <children>
{deps}          </children>
        </node>
        <node id="ModuleInfo">
          <attribute id="Author" type="LSString" value="umodm" />
          <attribute id="Folder" type="LSString" value="{folder}" />
          <attribute id="MD5" type="LSString" value="" />
          <attribute id="Name" type="LSString" value="{name}" />
          <attribute id="UUID" type="FixedString" value="{uuid}" />
          <attribute id="Version64" type="int64" value="{version64}" />
        </node>
      </children>
    </node>
  </region>
</save>
"#
    )
}

/// A v18 pak, as LSLib writes them for the released game, of `files`, each
/// LZ4-compressed.
pub(crate) fn pak(files: &[(&str, &[u8])]) -> Vec<u8> {
    let files: Vec<TestFile> = files
        .iter()
        .map(|(path, data)| TestFile::new(path, data, Compression::Lz4))
        .collect();
    build(18, &files, false)
}

/// `Version64` of `major.minor.revision.build` (LSLib's PackedVersion).
pub(crate) fn v64(major: i64, minor: i64, revision: i64, build: i64) -> i64 {
    major << 55 | minor << 47 | revision << 31 | build
}

pub(crate) const FIXTURE_UUID: &str = "f1c7a2e0-0000-4000-8000-0000000000b3";
pub(crate) const LIB_UUID: &str = "f1c7a2e0-0000-4000-8000-00000000011b";
/// GustavX, Larian's campaign module: a dependency on the game itself.
pub(crate) const GUSTAVX_UUID: &str = "cb555efe-2d9e-131f-8195-a89329d218ea";

pub(crate) const TORCHES_UUID: &str = "f1c7a2e0-0000-4000-8000-0000000007c4";
pub(crate) const SCRIPTED_UUID: &str = "f1c7a2e0-0000-4000-8000-0000000005c1";

/// The fixtures' paks, by path under `packages/bg3/fixtures`: in `pak`, a
/// module that needs a made-up library and the game, and an override pak
/// with no meta.lsx; in `variants`, two variants of one module in folders
/// of their own, Bright at 1.0 and Dim at 1.1; in `scripts`, a module with
/// scripts for the Script Extender.
fn paks() -> Vec<(&'static str, Vec<u8>)> {
    let torches = |version64| {
        let meta = meta_lsx(TORCHES_UUID, "Torches", "Torches", version64, &[]);
        pak(&[("Mods/Torches/meta.lsx", meta.as_bytes())])
    };
    let meta = meta_lsx(
        FIXTURE_UUID,
        "FixtureMod",
        "Fixture Mod",
        v64(1, 2, 3, 4),
        &[
            (GUSTAVX_UUID, "GustavX", v64(4, 0, 0, 0)),
            (LIB_UUID, "FixtureLib", v64(1, 0, 0, 0)),
        ],
    );
    vec![
        (
            "variants/artifact/Bright/Torches.pak",
            torches(v64(1, 0, 0, 0)),
        ),
        (
            "variants/artifact/Dim/Torches.pak",
            torches(v64(1, 1, 0, 0)),
        ),
        (
            "scripts/artifact/Scripted.pak",
            pak(&[
                (
                    "Mods/Scripted/meta.lsx",
                    meta_lsx(SCRIPTED_UUID, "Scripted", "Scripted", v64(1, 0, 0, 0), &[])
                        .as_bytes(),
                ),
                (
                    "Mods/Scripted/ScriptExtender/Config.json",
                    br#"{"RequiredVersion": 1, "ModTable": "Scripted", "FeatureFlags": ["Lua"]}"#,
                ),
            ]),
        ),
        (
            "pak/artifact/FixtureMod/FixtureMod.pak",
            pak(&[
                ("Mods/FixtureMod/meta.lsx", meta.as_bytes()),
                (
                    "Public/FixtureMod/Stats/Generated/Data/Spell.txt",
                    b"made up\n",
                ),
            ]),
        ),
        (
            "pak/artifact/FixtureMod/FixtureOverride.pak",
            pak(&[(
                "Public/Shared/Stats/Generated/Data/Weapon.txt",
                b"made up\n",
            )]),
        ),
    ]
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures")
}

#[test]
fn the_fixture_paks_are_what_this_generator_builds() {
    for (name, built) in paks() {
        let path = fixtures().join(name);
        if std::env::var_os("BG3_FIXTURE_WRITE").is_some() {
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("creates it");
            std::fs::write(&path, &built).expect("writes the fixture");
        }
        let on_disk = std::fs::read(&path).expect("the fixture exists");
        assert!(
            on_disk == built,
            "{name} differs from its generator: rebuild it"
        );
    }
}

/// What `compile` makes of a fixture's artifact, as the host gives it.
fn compile_fixture(name: &str) -> compile::Mod {
    let root = fixtures().join(name).join("artifact");
    let mut paths = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).expect("reads the artifact") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = path.strip_prefix(&root).expect("under the artifact");
                paths.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let files: Vec<(String, Vec<u8>)> = paths
        .iter()
        .map(|p| (p.clone(), std::fs::read(root.join(p)).expect("reads")))
        .collect();
    let bytes = |path: &str| {
        files
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, b)| b.as_slice())
    };
    compile::compile(&paths, &bytes, &compile::whole_range(&files))
        .expect("compiles")
        .expect("a mod")
}

#[test]
fn the_variants_fixture_compiles_to_a_choice() {
    let compiled = compile_fixture("variants");
    assert_eq!(compiled.files, Vec::<String>::new());
    assert_eq!(compiled.choices.len(), 1);
    assert_eq!(compiled.choices[0].default, "Bright");
    assert_eq!(compiled.options.len(), 2);
    assert_eq!(compiled.provides, [format!("{TORCHES_UUID}@1.0.0.0")]);
    println!("{}", serde_json::to_string_pretty(&compiled).unwrap());
}

#[test]
fn the_scripts_fixture_asks_for_the_script_extender() {
    assert_eq!(compile_fixture("scripts").depends, ["bg3se"]);
    assert_eq!(compile_fixture("variants").depends, [""; 0]);
}

#[test]
fn the_fixture_compiles_to_its_expectation() {
    let compiled = compile_fixture("pak");
    assert_eq!(compiled.id, "fixture-mod");
    assert_eq!(compiled.name, "Fixture Mod");
    assert_eq!(
        compiled.files,
        [
            "FixtureMod/FixtureMod.pak",
            "FixtureMod/FixtureOverride.pak"
        ]
    );
    assert_eq!(compiled.strip, ["FixtureMod"]);
    assert_eq!(compiled.provides, [format!("{FIXTURE_UUID}@1.2.3.4")]);
    assert_eq!(compiled.depends, [format!("{LIB_UUID}@>=1.0.0.0")]);
    assert_eq!(compiled.conflicts, [FIXTURE_UUID]);
    let fields = &compiled.metadata["FixtureMod/FixtureMod.pak"];
    assert_eq!(fields["UUID"], Value::Text(FIXTURE_UUID.into()));
    assert_eq!(fields["Folder"], Value::Text("FixtureMod".into()));
    assert_eq!(
        fields["Version64"],
        Value::Text(v64(1, 2, 3, 4).to_string())
    );
    assert_eq!(compiled.metadata.len(), 1);
    assert_eq!(compiled.notes.len(), 1, "{:?}", compiled.notes);
    assert!(compiled.notes[0].starts_with("the load order of FixtureMod/FixtureOverride.pak"));
}
