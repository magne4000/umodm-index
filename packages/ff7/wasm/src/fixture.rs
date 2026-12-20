//! The generator of the `iro` format fixture's artifact,
//! `packages/ff7/fixtures/iro/artifact/test.iro`: a made-up mod.
//!
//! The test checks the file holds what this module builds. To rebuild it
//! after a change here, run the crate's tests with `FF7_FIXTURE_WRITE=1`:
//!
//! ```sh
//! FF7_FIXTURE_WRITE=1 cargo test --manifest-path packages/ff7/wasm/Cargo.toml fixture
//! ```
//!
//! then update `packages/ff7/fixtures/iro/expect.toml` to what `compile`
//! returns for it.

use crate::iro::build::{LZMA_STORED, LZMA_TEXT, archive, table};
use crate::{compile, iro};

/// The fixture's `mod.xml`: two choices, a folder always on, a nested one
/// a choice switches on, and one that waits on the running game.
const MOD_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<ModInfo>
  <ID>00000000-0000-0000-0000-0000000000f7</ID>
  <Name>Fixture Mod</Name>
  <Author>umodm</Author>
  <ConfigOption>
    <Type>Bool</Type>
    <Default>1</Default>
    <ID>Night</ID>
    <Name>Night scenes</Name>
  </ConfigOption>
  <ConfigOption>
    <Type>List</Type>
    <Default>0</Default>
    <ID>Style</ID>
    <Name>Menu style</Name>
    <Option Value="0" Name="Plain" />
    <Option Value="1" Name="Neat" />
  </ConfigOption>
  <ModFolder Folder="base" />
  <ModFolder Folder="styles\neat" ActiveWhen="Style = 1" />
  <Conditional Folder="night" ActiveWhen="Night = 1">
    <RuntimeVar Var="FieldID" Values="1" />
  </Conditional>
</ModInfo>
"#;

/// The fixture's files: a path, whether it is stored LZMA, its stored bytes.
fn files() -> Vec<(&'static str, bool, &'static [u8])> {
    vec![
        ("mod.xml", false, MOD_XML.as_bytes()),
        ("hext/fixture.txt", false, b"# made up\n"),
        ("base/kernel/made-up.bin", false, b"base"),
        ("base/battle/made-up.txt", true, &LZMA_STORED),
        ("styles/neat/menu/made-up.tex", false, b"neat"),
        ("night/field/made-up.bin", false, b"night"),
    ]
}

/// The fixture artifact's path.
fn artifact() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/iro/artifact/test.iro")
}

#[test]
fn the_fixture_artifact_is_what_this_generator_builds() {
    let built = archive(&files());
    if std::env::var_os("FF7_FIXTURE_WRITE").is_some() {
        std::fs::write(artifact(), &built).expect("writes the fixture");
    }
    let on_disk = std::fs::read(artifact()).expect("the fixture exists");
    assert!(
        on_disk == built,
        "test.iro differs from its generator: rebuild it"
    );

    let entries = table(&built).0.expect("a table");
    let lzma = entries.iter().find(|e| e.encoded).expect("an LZMA entry");
    let stored = &built[lzma.offset as usize..(lzma.offset + lzma.length) as usize];
    assert_eq!(iro::decode(&lzma.path, stored).expect("decodes"), LZMA_TEXT);
    let paths: Vec<String> = entries.iter().map(|e| e.path.clone()).collect();
    let compiled = compile::compile(&paths, Some(MOD_XML.as_bytes())).expect("compiles");
    assert_eq!(compiled.options.len(), 2, "{compiled:#?}");
}
