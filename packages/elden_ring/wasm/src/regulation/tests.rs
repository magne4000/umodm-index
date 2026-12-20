//! End-to-end tests on a tiny synthetic regulation built in memory.

use super::*;

fn row(id: i32, fill: u8) -> Row {
    Row {
        id,
        name: Some(String::new()),
        data: vec![fill; 8],
    }
}

fn vanilla(compression: Compression) -> Regulation {
    let mut reg = Regulation::new(*b"11730034", compression);
    reg.iv = *b"0123456789abcdef";
    let mut weapons = Param::new("EQUIP_PARAM_WEAPON_ST", 3);
    weapons.rows = vec![row(1000, 1), row(2000, 2), row(3000, 3)];
    let mut speffects = Param::new("SP_EFFECT_PARAM_ST", 7);
    speffects.rows = vec![
        Row {
            id: 10,
            name: None,
            data: vec![10; 12],
        },
        Row {
            id: 20,
            name: None,
            data: vec![20; 12],
        },
        // A second row with the same id, as some shipped params have.
        Row {
            id: 20,
            name: None,
            data: vec![21; 12],
        },
    ];
    reg.files.push(BinderFile::new(
        0,
        r"N:\Test\EquipParamWeapon.param",
        FileContent::Param(weapons),
    ));
    reg.files.push(BinderFile::new(
        1,
        r"N:\Test\SpEffectParam.param",
        FileContent::Param(speffects),
    ));
    reg
}

fn weapons(reg: &mut Regulation) -> &mut Param {
    reg.param_mut("EquipParamWeapon").unwrap()
}

fn speffects(reg: &mut Regulation) -> &mut Param {
    reg.param_mut("SpEffectParam").unwrap()
}

#[test]
fn encode_then_decode_gives_the_regulation_back() {
    for compression in [Compression::Zstd { level: 15 }, Compression::ER_DFLT] {
        let reg = vanilla(compression);
        let bytes = encode(&reg).unwrap();
        assert_eq!(&bytes[..16], b"0123456789abcdef");
        assert_eq!(bytes.len() % 16, 0);
        let back = decode(&bytes).unwrap();
        assert_eq!(back, reg);
        // Decoding loses nothing: re-encoding is byte-identical.
        assert_eq!(encode(&back).unwrap(), bytes);
    }
}

#[test]
fn the_envelope_is_the_dcx_zero_padded_and_encrypted() {
    let bytes = encode(&vanilla(Compression::Zstd { level: 15 })).unwrap();
    let (iv, plain) = crypto::decrypt(&bytes).unwrap();
    assert_eq!(&iv, b"0123456789abcdef");
    assert_eq!(&plain[..4], b"DCX\0");
    assert_eq!(&plain[0x28..0x2C], b"ZSTD");
    let (_, binder) = dcx::decompress(&plain).unwrap();
    assert_eq!(&binder[..4], b"BND4");
    assert_eq!(&binder[0x18..0x20], b"11730034");
}

#[test]
fn param_names_come_from_member_file_names() {
    let reg = vanilla(Compression::ER_DFLT);
    let names: Vec<_> = reg.params().map(|(n, _)| n).collect();
    assert_eq!(names, ["EquipParamWeapon", "SpEffectParam"]);
    assert_eq!(param_name("a/b/X.PARAM"), Some("X"));
    assert_eq!(param_name(r"a\b\X.fmg"), None);
}

#[test]
fn diff_names_added_changed_and_removed_rows() {
    let base = vanilla(Compression::ER_DFLT);
    let mut m = base.clone();
    weapons(&mut m).rows[1].data[0] = 99; // change 2000
    weapons(&mut m).rows.push(row(4000, 4)); // add 4000
    speffects(&mut m).rows.remove(1); // drop the first id-20 row
    // Round-trip the mod through its file form, as a real mod arrives.
    let m = decode(&encode(&m).unwrap()).unwrap();

    let changes = diff(&base, &m);
    let summary: Vec<(&str, &str)> = changes
        .iter()
        .map(|c| {
            let kind = match c.kind {
                ChangeKind::Added(_) => "added",
                ChangeKind::Changed(_) => "changed",
                ChangeKind::Removed => "removed",
            };
            (c.key.as_str(), kind)
        })
        .collect();
    // Removing the first of two id-20 rows leaves one: occurrence 0 now
    // holds the old second row's bytes, and occurrence 1 is gone.
    assert_eq!(
        summary,
        [
            ("EquipParamWeapon:2000", "changed"),
            ("EquipParamWeapon:4000", "added"),
            ("SpEffectParam:20", "changed"),
            ("SpEffectParam:20#1", "removed"),
        ]
    );
    assert!(diff(&base, &base).is_empty());
}

#[test]
fn merge_applies_mods_in_order_and_reports_shared_rows() {
    let base = vanilla(Compression::Zstd { level: 15 });

    let mut a = base.clone();
    weapons(&mut a).rows[0].data = vec![0xAA; 8]; // 1000, also changed by b
    weapons(&mut a).rows.push(row(2500, 0xA5)); // added, sorts between 2000 and 3000
    weapons(&mut a).rows.sort_by_key(|r| r.id);
    speffects(&mut a).rows[0].data = vec![0xAB; 12]; // 10, also changed by b identically

    let mut b = base.clone();
    weapons(&mut b).rows[0].data = vec![0xBB; 8];
    weapons(&mut b).rows.retain(|r| r.id != 3000); // removed
    speffects(&mut b).rows[0].data = vec![0xAB; 12];

    let mods = [a, b].map(|m| decode(&encode(&m).unwrap()).unwrap());
    let merged = merge(&base, &mods).unwrap();

    let ids: Vec<i32> = merged
        .regulation
        .param("EquipParamWeapon")
        .unwrap()
        .rows
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, [1000, 2000, 2500]);
    let w = merged.regulation.param("EquipParamWeapon").unwrap();
    assert_eq!(w.rows[0].data, vec![0xBB; 8], "the later mod wins");
    assert_eq!(w.rows[2].data, vec![0xA5; 8]);
    assert_eq!(
        merged.regulation.param("SpEffectParam").unwrap().rows[0].data,
        vec![0xAB; 12]
    );

    assert_eq!(
        merged.conflicts,
        [
            Conflict {
                key: "EquipParamWeapon:1000".into(),
                mods: vec![0, 1],
                same_result: false
            },
            Conflict {
                key: "SpEffectParam:10".into(),
                mods: vec![0, 1],
                same_result: true
            },
        ]
    );

    // The merged regulation encodes in vanilla's envelope and reads back.
    let bytes = encode(&merged.regulation).unwrap();
    assert_eq!(&bytes[..16], &base.iv);
    let back = decode(&bytes).unwrap();
    assert_eq!(back, merged.regulation);
    assert_eq!(back.compression, base.compression);
}

#[test]
fn merge_without_mods_is_vanilla() {
    let base = vanilla(Compression::ER_DFLT);
    let merged = merge(&base, &[]).unwrap();
    assert_eq!(merged.regulation, base);
    assert_eq!(encode(&merged.regulation).unwrap(), encode(&base).unwrap());
}

#[test]
fn a_param_only_a_mod_has_is_appended() {
    let base = vanilla(Compression::ER_DFLT);
    let mut m = base.clone();
    let mut extra = Param::new("NEW_PARAM_ST", 1);
    extra.rows = vec![row(5, 5)];
    m.files.push(BinderFile::new(
        9,
        r"N:\Test\NewParam.param",
        FileContent::Param(extra.clone()),
    ));
    let merged = merge(&base, &[m]).unwrap();
    assert_eq!(merged.regulation.param("NewParam"), Some(&extra));
    assert_eq!(merged.regulation.files.last().unwrap().id, 9);
}

#[test]
fn merge_refuses_a_mod_with_another_row_size() {
    let base = vanilla(Compression::ER_DFLT);
    let mut m = base.clone();
    for r in &mut weapons(&mut m).rows {
        r.data.push(0);
    }
    let err = merge(&base, &[base.clone(), m]).unwrap_err();
    assert!(
        matches!(&err, Error::Incompatible { param, mod_index: 1, .. } if param == "EquipParamWeapon"),
        "{err}"
    );
}

#[test]
fn decode_rejects_bad_input_without_panicking() {
    assert!(matches!(decode(&[0; 15]), Err(Error::Format { .. })));
    assert!(matches!(decode(&[0; 33]), Err(Error::Format { .. })));
    // Valid envelope, garbage inside.
    let junk = crypto::encrypt(&[0; 16], b"DCX\0 not really".to_vec());
    assert!(decode(&junk).is_err());
    // Truncations of a real encoding fail cleanly at every block boundary.
    let bytes = encode(&vanilla(Compression::Zstd { level: 15 })).unwrap();
    for len in (16..bytes.len()).step_by(16) {
        assert!(decode(&bytes[..len]).is_err(), "truncated to {len}");
    }
}

#[test]
fn duplicate_param_names_are_refused() {
    let mut reg = vanilla(Compression::ER_DFLT);
    let copy = reg.files[0].clone();
    reg.files.push(BinderFile {
        name: r"N:\Other\EquipParamWeapon.param".into(),
        id: 7,
        ..copy
    });
    let bytes = encode(&reg).unwrap();
    assert_eq!(
        decode(&bytes),
        Err(Error::DuplicateParam("EquipParamWeapon".into()))
    );
}

#[test]
fn applying_a_mods_records_is_merging_it() {
    let base = vanilla(Compression::Zstd { level: 15 });
    let mut m = base.clone();
    weapons(&mut m).rows[1].data[0] = 99; // change 2000
    weapons(&mut m).rows.push(row(2500, 4)); // add 2500
    weapons(&mut m).rows.sort_by_key(|r| r.id);
    speffects(&mut m).rows.remove(2); // drop the second id-20 row
    let mut extra = Param::new("NEW_PARAM_ST", 1);
    extra.rows = vec![row(5, 5)];
    m.files.push(BinderFile::new(
        9,
        r"N:\Test\NewParam.param",
        FileContent::Param(extra),
    ));
    let m = decode(&encode(&m).unwrap()).unwrap();

    let records: Vec<String> = diff(&base, &m).into_iter().map(|c| c.key).collect();
    assert_eq!(
        records,
        [
            "EquipParamWeapon:2000",
            "EquipParamWeapon:2500",
            "SpEffectParam:20#1",
            "NewParam:5"
        ]
    );
    let mut applied = base.clone();
    assert_eq!(apply_records(&mut applied, &m, &records).unwrap(), 4);
    assert_eq!(
        applied,
        merge(&base, std::slice::from_ref(&m)).unwrap().regulation
    );

    // Over an earlier merge, the records' rows only.
    let mut other = base.clone();
    weapons(&mut other).rows[0].data = vec![0xEE; 8];
    let mut layered = merge(&base, &[other.clone()]).unwrap().regulation;
    apply_records(&mut layered, &m, &records).unwrap();
    assert_eq!(layered, merge(&base, &[other, m]).unwrap().regulation);
}

#[test]
fn record_keys_parse_back() {
    assert_eq!(
        parse_key("EquipParamWeapon:1000"),
        Some(("EquipParamWeapon", 1000, 0))
    );
    assert_eq!(
        parse_key("SpEffectParam:-5#2"),
        Some(("SpEffectParam", -5, 2))
    );
    assert_eq!(parse_key(&row_key("A", 7, 3)), Some(("A", 7, 3)));
    assert_eq!(parse_key("A:7#0"), None);
    assert_eq!(parse_key("A"), None);
    assert_eq!(parse_key("A:x"), None);
}
