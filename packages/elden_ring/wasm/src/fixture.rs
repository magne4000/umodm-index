//! The generator of the package's made-up binary files: the regulation the
//! fixtures' installation ships, the mods' regulation.bin files, and a DLL.
//!
//! The test checks the files hold what this module builds. To rebuild them
//! after a change here, run the crate's tests with `ER_FIXTURE_WRITE=1`:
//!
//! ```sh
//! ER_FIXTURE_WRITE=1 cargo test --manifest-path packages/elden_ring/wasm/Cargo.toml fixture
//! ```
//!
//! It also writes the regulations the `regulation-merge` and
//! `regulation-same-row` cases leave, `elden_ring-merged.bin` and
//! `elden_ring-same-row.bin` in the system's temporary folder: each case's
//! `sha256` is its SHA-256. Then update the expectations: the format
//! fixture's records in `fixtures/regulation/expect.toml`, the mods' in
//! `fixtures/mod-folder/fixture.toml`.

use std::path::{Path, PathBuf};

use crate::dll;
use crate::regulation::{self, BinderFile, Compression, FileContent, Param, Regulation, Row};

/// A mod's changes: (param, row index, the byte the row is filled with).
pub type Changes = &'static [(&'static str, usize, u8)];

/// `randomizer`: changes `EquipParamWeapon:1000`.
pub const RANDOMIZER: Changes = &[("EquipParamWeapon", 0, 0xA1)];
/// `overhaul`: changes `EquipParamWeapon:3000` and `SpEffectParam:10`.
pub const OVERHAUL: Changes = &[("EquipParamWeapon", 2, 0xB3), ("SpEffectParam", 0, 0xB0)];
/// `rebalance`: changes `EquipParamWeapon:1000`, as `randomizer` does.
pub const REBALANCE: Changes = &[("EquipParamWeapon", 0, 0xD1)];
/// The format fixture's mod: changes `EquipParamWeapon:2000` and the second
/// row of id 20, `SpEffectParam:20#1`.
const FORMAT_MOD: Changes = &[("EquipParamWeapon", 1, 0xC2), ("SpEffectParam", 2, 0xC3)];

/// The made-up installation's regulation: two params, one with two rows
/// of one id, ZSTD as the game's current regulations.
pub fn base() -> Regulation {
    let mut reg = Regulation::new(*b"11730034", Compression::Zstd { level: 15 });
    reg.iv = *b"umodm fixture iv";
    let mut weapons = Param::new("EQUIP_PARAM_WEAPON_ST", 3);
    weapons.rows = [(1000, 1), (2000, 2), (3000, 3)]
        .map(|(id, fill)| Row {
            id,
            name: Some(String::new()),
            data: vec![fill; 8],
        })
        .to_vec();
    let mut effects = Param::new("SP_EFFECT_PARAM_ST", 7);
    effects.rows = [(10, 10), (20, 20), (20, 21)]
        .map(|(id, fill)| Row {
            id,
            name: Some(String::new()),
            data: vec![fill; 12],
        })
        .to_vec();
    reg.files.push(BinderFile::new(
        0,
        r"N:\GR\data\Param\param\GameParam\EquipParamWeapon.param",
        FileContent::Param(weapons),
    ));
    reg.files.push(BinderFile::new(
        1,
        r"N:\GR\data\Param\param\GameParam\SpEffectParam.param",
        FileContent::Param(effects),
    ));
    reg
}

/// The base with a mod's changes, as a param editor saves it: a zero IV.
fn modded(changes: Changes) -> Regulation {
    let mut reg = base();
    reg.iv = [0; 16];
    for &(param, row, fill) in changes {
        let row = &mut reg.param_mut(param).expect("a fixture param").rows[row];
        row.data.fill(fill);
    }
    reg
}

pub fn base_bytes() -> Vec<u8> {
    regulation::encode(&base()).expect("encodes")
}

pub fn case_mod_bytes(changes: Changes) -> Vec<u8> {
    regulation::encode(&modded(changes)).expect("encodes")
}

pub fn format_mod_bytes() -> Vec<u8> {
    case_mod_bytes(FORMAT_MOD)
}

/// What `regulation-merge` leaves: `randomizer` then `overhaul` over the
/// base.
pub fn merged_bytes() -> Vec<u8> {
    let mods = [modded(RANDOMIZER), modded(OVERHAUL)];
    let merged = regulation::merge(&base(), &mods).expect("merges");
    assert!(merged.conflicts.is_empty());
    regulation::encode(&merged.regulation).expect("encodes")
}

/// What `regulation-same-row` leaves: `randomizer` then `rebalance`, which
/// change one row, over the base, as the transform applies them: the later
/// one's row wins.
pub fn same_row_bytes() -> Vec<u8> {
    let records = ["EquipParamWeapon:1000".to_owned()];
    let mut target = base();
    for changes in [RANDOMIZER, REBALANCE] {
        regulation::apply_records(&mut target, &modded(changes), &records).expect("applies");
    }
    assert_eq!(
        target
            .param("EquipParamWeapon")
            .expect("a fixture param")
            .rows[0]
            .data,
        [0xD1; 8]
    );
    regulation::encode(&target).expect("encodes")
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures")
}

#[test]
fn the_fixture_regulations_are_what_this_generator_builds() {
    let files: [(&str, Vec<u8>); 19] = [
        ("regulation/base.bin", base_bytes()),
        ("regulation/artifact/mod/regulation.bin", format_mod_bytes()),
        ("mod-folder/base.bin", base_bytes()),
        ("mod-folder/randomizer.bin", case_mod_bytes(RANDOMIZER)),
        ("mod-folder/overhaul.bin", case_mod_bytes(OVERHAUL)),
        ("mod-folder/rebalance.bin", case_mod_bytes(REBALANCE)),
        ("installer/base.bin", base_bytes()),
        (
            "installer/artifact/Options/Hard/regulation.bin",
            case_mod_bytes(OVERHAUL),
        ),
        (
            "installer/artifact/Options/Easy/regulation.bin",
            case_mod_bytes(RANDOMIZER),
        ),
        ("variants/base.bin", base_bytes()),
        (
            "variants/artifact/Red Cape/regulation.bin",
            case_mod_bytes(RANDOMIZER),
        ),
        ("profile/base.bin", base_bytes()),
        (
            "profile/artifact/Big Mod/mod/regulation.bin",
            case_mod_bytes(OVERHAUL),
        ),
        ("engine-2/base.bin", base_bytes()),
        (
            "engine-2/artifact/mod/regulation.bin",
            case_mod_bytes(RANDOMIZER),
        ),
        ("profiles/base.bin", base_bytes()),
        (
            "profiles/artifact/easy/regulation.bin",
            case_mod_bytes(RANDOMIZER),
        ),
        (
            "profiles/artifact/hard/regulation.bin",
            case_mod_bytes(OVERHAUL),
        ),
        (
            "extension/artifact/Coop/coop.dll",
            dll::tests::dll(&["modengine_ext_init"]),
        ),
    ];
    let write = std::env::var_os("ER_FIXTURE_WRITE").is_some();
    if write {
        let temp = std::env::temp_dir();
        std::fs::write(temp.join("elden_ring-merged.bin"), merged_bytes())
            .expect("writes the merged regulation");
        std::fs::write(temp.join("elden_ring-same-row.bin"), same_row_bytes())
            .expect("writes the same-row regulation");
    }
    for (path, built) in files {
        let path = fixtures().join(path);
        if write {
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("makes the folder");
            std::fs::write(&path, &built).expect("writes the fixture");
        }
        let on_disk = std::fs::read(&path).expect("the fixture exists");
        assert!(
            on_disk == built,
            "{} differs from its generator: rebuild it",
            path.display()
        );
    }
}
