//! Merges into small made-up packages.

use super::config;
use super::object::{self, Body, List, Object};
use super::package::{Export, Game, Name, Package, Reader, put};
use super::port::class_import;
use super::props::Value;
use super::script::{Compiler, object_class};
use super::texts;
use super::transform::{Content, apply, make, same};

/// A package with nothing in it.
pub fn empty(game: Game, file: &str) -> Package {
    let versions: [u16; 2] = match game {
        Game::Le1 => [684, 171],
        Game::Le2 => [684, 168],
        Game::Le3 => [685, 205],
    };
    let mut head = 0x9E2A_83C1_u32.to_le_bytes().to_vec();
    versions
        .iter()
        .for_each(|version| head.extend(version.to_le_bytes()));
    let mut tail = 5_i32.to_le_bytes().to_vec();
    tail.extend(b"None\0");
    put(&mut tail, 0);
    // Its header has 110 bytes here, and its tables follow.
    let end = 125;
    for part in [0, end, 0, end, 0, end] {
        put(&mut tail, part);
    }
    tail.resize(end as usize - 12, 0);
    put(&mut head, end);
    head.extend(tail);
    Package::read(file, head.into()).unwrap()
}

/// Adds an object of the class `holder`.`class`.
fn add(
    package: &mut Package,
    outer: i32,
    name: &str,
    (holder, class): (&str, &str),
    list: List,
    after: &[u8],
) -> i32 {
    let class = class_import(package, holder, class);
    let mut data = vec![0; 4];
    list.write(package, &mut data);
    data.extend(after);
    let mut export = Export::new(class, 0, outer, 0, data);
    export.name = package.put_name(&Name::parse(name));
    package.add_export(export)
}

pub fn merge_file(manifest: &str) -> Vec<u8> {
    merge_with(manifest, &[])
}

/// A merge file that brings `assets`, each with its name.
pub fn merge_with(manifest: &str, assets: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let text = |out: &mut Vec<u8>, text: &str| {
        put(out, text.len() as i32 + 1);
        out.extend(text.as_bytes());
        out.push(0);
    };
    let mut out = b"M3MM\x01".to_vec();
    text(&mut out, manifest);
    put(&mut out, assets.len() as i32);
    for (name, bytes) in assets {
        out.extend(b"MMV1");
        text(&mut out, name);
        put(&mut out, bytes.len() as i32);
        out.extend(bytes);
    }
    out
}

/// One effect of the mod `src`, and its member's bytes.
fn effect(src: &str, target: &str, record: &str, members: &[&str]) -> String {
    let members = members.join("\",\"");
    format!(
        r#"{{"src":"{src}","target":"game:Game/{target}","records":["{record}"],"members":["{members}"]}}"#
    )
}

#[test]
fn merges_change_a_property_one_after_the_other() {
    let mut package = empty(Game::Le3, "SFXGame");
    let mut list = List::default();
    list.set(&mut package, "Speed", Value::Int(1));
    list.set(&mut package, "Label", Value::Str("old".into()));
    add(
        &mut package,
        0,
        "Thing_2",
        ("Engine", "Thing"),
        list,
        b"rest",
    );
    let shipped = package.write().unwrap();

    let update = |name: &str, kind: &str, value: &str| {
        merge_file(&format!(
            r#"{{"game":"LE3","files":[{{"filename":"SFXGame.pcc","changes":[{{"entryname":
                "Thing_2","propertyupdates":[{{"propertyname":"{name}","propertytype":"{kind}",
                "propertyvalue":"{value}"}}]}}]}}]}}"#
        ))
    };
    let target = "ME3/BioGame/CookedPCConsole/SFXGame.pcc";
    let effects = ["a", "b"].map(|src| effect(src, target, "Thing_2", &["m.m3m"]));
    let files = vec![
        ("a:m.m3m".to_owned(), update("Speed", "IntProperty", "7")),
        ("b:m.m3m".to_owned(), update("Label", "StrProperty", "new")),
    ];
    let both = apply(&effects, Some(&shipped), files.clone()).unwrap();
    let first = apply(&effects[..1], Some(&shipped), files.clone()).unwrap();
    let after = apply(&effects[1..], Some(&first), files.clone()).unwrap();
    for bytes in [both, after] {
        let merged = Package::read("SFXGame", bytes.into()).unwrap();
        let thing = merged.find_export("Thing_2").unwrap();
        let list = Object::open(&merged, thing).unwrap().list;
        assert_eq!(list.int("Speed"), Some(7));
        assert_eq!(list.text("Label").as_deref(), Some("new"));
        assert!(merged.data(thing).unwrap().ends_with(b"rest"));
    }
    let error = apply(&effects, None, files).unwrap_err();
    assert!(error.starts_with("Game/ME3"), "{error}");
    assert!(error.ends_with("is missing from the game"), "{error}");
}

/// A package the others point at, with the class all others come from and `classes`,
/// each a script.
fn classes(file: &str, classes: &[(&str, &str)]) -> Vec<u8> {
    let mut package = empty(Game::Le3, file);
    object_class(&mut package);
    let mut compiler = Compiler::new(&[], &package).unwrap();
    for (name, text) in classes {
        let made = compiler.class(&mut package, &[], 0, None, name, text);
        made.unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    package.write().unwrap()
}

#[test]
fn a_merge_is_the_same_while_the_classes_it_asks_for_are() {
    const THING: &str = "class Thing extends Base; var int Speed; var float Range;";
    let base = ("Base", "class Base extends Object; var string Label;");
    let below = |more: &[(&str, &str)]| {
        let all = [&[base][..], more].concat();
        let path = "game:Game/ME3/BioGame/CookedPCConsole/SFXGame.pcc";
        vec![(path.to_owned(), classes("SFXGame", &all))]
    };
    let shipped = {
        let mut package = empty(Game::Le3, "BioD_Lvl");
        let mut list = List::default();
        list.set(&mut package, "Speed", Value::Int(1));
        let class = ("SFXGame", "Thing");
        add(&mut package, 0, "Thing_2", class, list, b"rest");
        package.write().unwrap()
    };
    let change = |change: &str| {
        let manifest = format!(
            r#"{{"game":"LE3","files":[{{"filename":"BioD_Lvl.pcc","changes":[{{"entryname":
                "Thing_2",{change}}}]}}]}}"#
        );
        vec![("a:m.m3m".to_owned(), merge_file(&manifest))]
    };
    let target = "ME3/BioGame/CookedPCConsole/BioD_Lvl.pcc";
    let effects = [effect("a", target, "Thing_2", &["m.m3m"])];
    let property = |name: &str, kind: &str, value: &str| {
        change(&format!(
            r#""propertyupdates":[{{"propertyname":"{name}","propertytype":"{kind}",
                "propertyvalue":"{value}"}}]"#
        ))
    };
    let merged = |merge: Vec<(String, Vec<u8>)>, below: Vec<(String, Vec<u8>)>| {
        let inputs = merge.into_iter().chain(below).collect();
        make(&effects, Some(shipped.clone()), inputs).unwrap()
    };
    let speed = || property("Speed", "IntProperty", "7");
    let made = merged(speed(), below(&[("Thing", THING)]));
    let told = made.partly.expect("it reads few classes");
    assert_eq!(told.inputs.len(), 1);
    let Content::Parts(parts) = made.content else {
        panic!("a package is made part by part");
    };
    let bytes = parts.file(&shipped).unwrap();

    // Another class does not count, nor what comes with one that does not change.
    let other = [("Other", "class Other; var int Size;"), ("Thing", THING)];
    assert_eq!(same(&told.told, below(&other)), Ok(true));
    let inputs = speed().into_iter().chain(below(&other)).collect();
    assert!(apply(&effects, Some(&shipped), inputs).unwrap() == bytes);
    for changed in [
        "class Thing extends Base; var float Speed; var float Range;",
        "class Thing extends Object; var int Speed; var float Range;",
    ] {
        let now = below(&[("Thing", changed)]);
        assert_eq!(same(&told.told, now), Ok(false), "{changed}");
    }
    assert_eq!(same(&told.told, below(&[])), Ok(false));
    assert_eq!(same(&told.told, Vec::new()), Ok(false));
    let damaged = vec![("game:Game/ME3/SFXGame.pcc".to_owned(), b"no".to_vec())];
    assert!(same(&told.told, damaged).is_err());

    // A list is written by the scripts' compiler, which reads every class.
    let list = property("Names", "ArrayProperty", "(\\\"a\\\")");
    let thing = "class Thing extends Base; var array<string> Names; var int Speed;";
    assert!(merged(list, below(&[("Thing", thing)])).partly.is_none());
}

#[test]
fn settings_change_in_the_folder_of_their_own_dlc() {
    let delta = b"[BIOUI.ini A.B]\r\n+x=2\r\n-y=1\r\n[BIOGame.ini C]\r\nz=1\r\n";
    let files = vec![("a:c.m3cd".to_owned(), delta.to_vec())];
    let folder = "ME2/BioGame/DLC/DLC_MOD_A/CookedPCConsole";
    let one = |file: &str, prior: Option<&[u8]>| {
        let effects = [effect(
            "a",
            &format!("{folder}/{file}"),
            "DLC_MOD_A/c.m3cd",
            &["c.m3cd"],
        )];
        config::text(&apply(&effects, prior, files.clone()).unwrap())
    };
    let shipped = b"[A.B]\r\n+x=1\r\ny=1\r\n";
    assert_eq!(
        one("BIOUI.ini", Some(shipped)),
        "[A.B]\r\n+x=1\r\n+x=2\r\n-y=1\r\n"
    );
    assert_eq!(one("BIOGame.ini", None), "[C]\r\nz=1\r\n");

    let folder = "ME3/BioGame/DLC/DLC_MOD_A/CookedPCConsole/Default_DLC_MOD_A.bin";
    let bytes = apply(
        &[effect("a", folder, "DLC_MOD_A/c.m3cd", &["c.m3cd"])],
        None,
        files,
    );
    let settings = config::read_compiled(&bytes.unwrap()).unwrap();
    let values = settings
        .get("BIOUI")
        .unwrap()
        .sections
        .get("a.b")
        .unwrap()
        .get("x")
        .unwrap();
    assert_eq!(values[0].text, "2");
}

/// Mass Effect 1 stops at a table that lies behind what looks into it.
#[test]
fn the_data_lies_in_the_table_s_order_after_a_change() {
    let mut package = empty(Game::Le1, "Engine");
    let mut wanted = Vec::new();
    for i in 0..9_u8 {
        // Three fill a chunk, and the fifth holds nothing.
        let after = vec![i; if i == 4 { 0 } else { 0x5_0000 }];
        let name = format!("Thing_{i}");
        let class = ("Engine", "Thing");
        let index = add(&mut package, 0, &name, class, List::default(), &after);
        wanted.push(package.data(index).unwrap().into_owned());
    }
    let shipped = package.write().unwrap();
    let mut package = Package::read("Engine", shipped.into()).unwrap();
    wanted[1] = vec![7; 0x2_0001];
    package.set_data(2, wanted[1].clone());
    let class = ("Engine", "Thing");
    add(&mut package, 0, "New", class, List::default(), b"new");
    wanted.push(package.data(10).unwrap().into_owned());

    let merged = Package::read("Engine", package.write().unwrap().into()).unwrap();
    let mut next = merged.export(1).unwrap().offset();
    for (i, wanted) in wanted.iter().enumerate() {
        let index = i as i32 + 1;
        assert_eq!(merged.export(index).unwrap().offset(), next, "{index}");
        assert!(merged.data(index).unwrap() == *wanted, "{index}");
        next += wanted.len();
    }
}

/// The third game's `BioP_Global`, which has one outfit for Liara.
fn global() -> Vec<u8> {
    let mut package = empty(Game::Le3, "BioP_Global");
    let level = ("Engine", "LevelStreamingKismet");
    let stream = add(
        &mut package,
        0,
        "LevelStreamingKismet_4",
        level,
        List::default(),
        &[],
    );
    let mut info = List::default();
    info.set_objects(&mut package, "StreamingLevels", &[stream]);
    let chunks = ["BioH_Liara", "BioH_Liara_Explore"].map(|name| {
        let mut element = List::default();
        element.set(
            &mut package,
            "ChunkName",
            Value::Name(Name::parse(&format!("{name}_00"))),
        );
        let mut chunk = List::default();
        chunk.set(
            &mut package,
            "VirtualChunkName",
            Value::Name(Name::parse(name)),
        );
        chunk.set_array(&mut package, "Elements", Body::List(vec![element]));
        chunk
    });
    info.set_array(&mut package, "PlotStreaming", Body::List(chunks.into()));
    add(
        &mut package,
        0,
        "BioWorldInfo_0",
        ("SFXGame", "BioWorldInfo"),
        info,
        &[],
    );
    package.write().unwrap()
}

#[test]
fn outfits_of_two_mods_follow_the_game_s_own() {
    let outfit = |package: &str| {
        format!(
            r#"{{"game":"LE3","outfits":[{{"henchname":"Liara","henchpackage":"{package}",
            "highlightimage":"G.H","availableimage":"G.A","silhouetteimage":"G.S"}},]}}"#
        )
    };
    let mount = |priority: i32| [1, 0, 0, 0, priority].map(i32::to_le_bytes).concat();
    let dlc = "game:Game/ME3/BioGame/DLC";
    let files = vec![
        ("a:s.sqm".to_owned(), outfit("BioH_Liara_A").into_bytes()),
        ("b:s.sqm".to_owned(), outfit("BioH_Liara_B").into_bytes()),
        (
            "game:Game/ME3/BioGame/CookedPCConsole/BioP_Global.pcc".to_owned(),
            b"old".to_vec(),
        ),
        (
            format!("{dlc}/DLC_X/CookedPCConsole/BioP_Global.pcc"),
            b"older".to_vec(),
        ),
        (
            format!("{dlc}/DLC_X/CookedPCConsole/Mount.dlc"),
            mount(3000),
        ),
        (
            format!("{dlc}/DLC_Y/CookedPCConsole/BioP_Global.pcc"),
            global(),
        ),
        (
            format!("{dlc}/DLC_Y/CookedPCConsole/Mount.dlc"),
            mount(4000),
        ),
        // What the merge made of it before.
        (
            format!("{dlc}/DLC_MOD_M3_MERGE/CookedPCConsole/BioP_Global.pcc"),
            b"made".to_vec(),
        ),
        (
            format!("{dlc}/DLC_MOD_M3_MERGE/CookedPCConsole/Mount.dlc"),
            mount(45824),
        ),
        // The game does not load it: the folder has no mount file.
        (
            format!("{dlc}/DLC_Z/CookedPCConsole/BioP_Global.pcc"),
            b"no".to_vec(),
        ),
    ];
    let made = |file: &str| {
        let target = format!("ME3/BioGame/DLC/DLC_MOD_M3_MERGE/CookedPCConsole/{file}");
        let effects = [("a", "DLC_MOD_A/s.sqm"), ("b", "DLC_MOD_B/s.sqm")];
        let effects = effects.map(|(src, record)| effect(src, &target, record, &["s.sqm"]));
        apply(&effects, None, files.clone()).unwrap()
    };

    let package = Package::read("BioP_Global", made("BioP_Global.pcc").into()).unwrap();
    let info = package.find_export("BioWorldInfo_0").unwrap();
    let list = Object::open(&package, info).unwrap().list;
    let levels = list.objects("StreamingLevels");
    let names = levels.iter().map(|&level| {
        let list = Object::open(&package, level).unwrap().list;
        let named = list.name(&package, "PackageName");
        (
            package.path(level),
            named.map_or(String::new(), |name| name.to_string()),
        )
    });
    // The mod that mounts last comes first, as in Mod Manager.
    let expected = [
        ("LevelStreamingKismet_4", ""),
        ("LevelStreamingKismet_5", "BioH_Liara_B"),
        ("LevelStreamingKismet_6", "BioH_Liara_B_Explore"),
        ("LevelStreamingKismet_7", "BioH_Liara_A"),
        ("LevelStreamingKismet_8", "BioH_Liara_A_Explore"),
    ];
    let expected = expected.map(|(path, name)| (path.to_owned(), name.to_owned()));
    assert_eq!(names.collect::<Vec<_>>(), expected);
    let elements = list.items("PlotStreaming")[0].items("Elements");
    let conditions: Vec<_> = elements
        .iter()
        .map(|element| element.int("Conditional"))
        .collect();
    assert_eq!(conditions, [None, Some(10000), Some(10001)]);

    let conditions = made("ConditionalsDLC_MOD_M3_MERGE.cnd");
    let mut r = Reader::new(&conditions, 12);
    assert_eq!([(); 4].map(|()| r.i32().unwrap()), [10000, 28, 10001, 46]);
    // Each compares the plot number of Liara's outfit with its place.
    assert_eq!(conditions[46 + 9..46 + 13], 10152_i32.to_le_bytes());
    assert_eq!(conditions[46 + 14..], 2_i32.to_le_bytes());

    let settings = config::read_compiled(&made("Default_DLC_MOD_M3_MERGE.bin")).unwrap();
    let menu = settings
        .get("BioUI")
        .unwrap()
        .sections
        .get("sfxgame.sfxguidata_teamselect");
    let lines = menu.unwrap().get("selectappearances").unwrap();
    assert!(
        lines[1]
            .text
            .starts_with("(AppearanceId=256,MemberAppearanceValue=2,")
    );
    assert_eq!(made("Mount.dlc").len(), 108);
    assert!(made("DLC_MOD_M3_MERGE_FRA.tlk").starts_with(b"Tlk\0"));
}

#[test]
fn textures_go_in_one_file_the_last_list_winning() {
    let packed = |fill: u8| {
        let mut package = empty(Game::Le3, "TO_A");
        let mut list = List::default();
        let format = [Name::new("EPixelFormat", 0), Name::new("PF_BC7", 0)];
        let [of, value] = format;
        list.set(&mut package, "Format", Value::Enum(of, value));
        let mut mips = Vec::new();
        [1, 0, 16, 16, 0]
            .iter()
            .for_each(|&part| put(&mut mips, part));
        mips.extend([fill; 16]);
        // The sides, and what follows the mips.
        [4, 4, 0, 0, 0, 0, 0, 0]
            .iter()
            .for_each(|&part| put(&mut mips, part));
        let holder = ("Core", "Package");
        let outer = add(&mut package, 0, "GUI", holder, List::default(), &[]);
        add(
            &mut package,
            outer,
            "Icon",
            ("Engine", "Texture2D"),
            list,
            &mips,
        );
        package.write().unwrap()
    };
    let list = |package: &str| {
        let text = format!(
            r#"{{"game":"LE3","textures":[{{"sourcepackage":"{package}","textureifp":"GUI.Icon"}}]}}"#
        );
        text.into_bytes()
    };
    let target = "ME3/BioGame/DLC/DLC_MOD_A/CombinedTextureOverrides.btp";
    let one = |n: u8| {
        let members = [format!("{n}.m3to"), format!("TO_{n}.pcc")];
        effect(
            "a",
            target,
            "DLC_MOD_A/x",
            &members.each_ref().map(String::as_str),
        )
    };
    let files = vec![
        ("a:1.m3to".to_owned(), list("TO_1.pcc")),
        ("a:2.m3to".to_owned(), list("TO_2.pcc")),
        ("a:TO_1.pcc".to_owned(), packed(1)),
        ("a:TO_2.pcc".to_owned(), packed(2)),
    ];
    let out = apply(&[one(1), one(2)], None, files).unwrap();
    assert!(out.starts_with(b"LETEXM\x02\0"));
    assert_eq!(Reader::new(&out, 12).i32(), Ok(1));
    // 48 bytes of head, one entry, then its one mip.
    assert_eq!(out[48 + 836..48 + 836 + 16], [2; 16]);
}

#[test]
fn a_copy_takes_the_next_free_number() {
    let mut package = empty(Game::Le2, "A");
    let ids = ["X_2", "X_3", "X_5"];
    let ids = ids.map(|name| add(&mut package, 0, name, ("Engine", "X"), List::default(), &[]));
    let names = [ids[0], ids[0]].map(|id| {
        let copy = object::copy(&mut package, id).unwrap();
        package.path(copy)
    });
    assert_eq!(names, ["X_4", "X_6"]);
}

/// The bytes of a table, as the game's own tools write them, and its texts: 5 is "ab",
/// 9 is without letters and -3 is "b".
fn table() -> Vec<u8> {
    let mut out = Vec::new();
    for part in [3, 5, 1, 0, 9, 0, -1, -3, 1, 1] {
        put(&mut out, part);
    }
    // The root: a bit 1 leads to the zero, a bit 0 to a and b.
    put(&mut out, 5);
    out.extend([0, 1, 0, 2, 0]);
    out.extend([1, 0, 0]);
    out.extend([0, 3, 0, 4, 0]);
    out.extend([1, b'b', 0, 1, b'a', 0]);
    // a is 00, b is 01 and the zero is 1.
    put(&mut out, 2);
    for (length, bits) in [(3, 0b1_1000), (2, 0b110)] {
        put(&mut out, length);
        put(&mut out, 1);
        out.push(bits);
    }
    out
}

/// The package `BioA_Lvl`, which has the table `talk_D.tlk`.
fn with_table() -> Vec<u8> {
    let mut package = empty(Game::Le1, "BioA_Lvl");
    let holder = ("Core", "Package");
    let outer = add(&mut package, 0, "talk_D", holder, List::default(), &[]);
    let mut list = List::default();
    list.set(&mut package, "m_nHashTableSize", Value::Int(3));
    list.set(&mut package, "LanguageRef", Value::Int(7));
    let class = ("SFXGame", "BioTlkFile");
    add(&mut package, outer, "tlk", class, list, &table());
    package.write().unwrap()
}

/// `<number> <flags> <letters>` of each text of the table `talk_D.tlk`.
fn shown(package: &Package) -> Vec<String> {
    let index = package.find_export("talk_D.tlk").unwrap();
    let texts = texts::table(package, index).unwrap().into_iter();
    let line = |text: texts::Text| {
        let letters = text.letters.map(|text| String::from_utf16(&text).unwrap());
        format!(
            "{} {} {}",
            text.id,
            text.flags,
            letters.unwrap_or("-".into())
        )
    };
    texts.map(line).collect()
}

/// An XML of texts, as Mod Manager's tools write it.
pub fn texts_xml(texts: &[(i32, &str)]) -> Vec<u8> {
    let texts = texts.iter().map(|(id, text)| {
        format!(
            "    <string>\r\n        <id>{id}</id>\r\n        <flags>1</flags>\r\n        \
             <data>{text}</data>\r\n    </string>\r\n"
        )
    });
    let texts: String = texts.collect();
    let head = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n";
    format!("{head}<tlkFile Name=\"tlk\">\r\n{texts}</tlkFile>").into_bytes()
}

/// A packed file of `texts`, each with its name and the place of its option in `keys`.
pub fn packed_texts(texts: &[(&str, u8, Vec<u8>)], keys: &[&str]) -> Vec<u8> {
    use lzma_rust2::{LzmaOptions, LzmaWriter};
    use std::io::Write;
    let pack = |bytes: &[u8]| {
        let options = LzmaOptions::with_preset(1);
        let mut writer = LzmaWriter::new_no_header(Vec::new(), &options, false).unwrap();
        writer.write_all(bytes).unwrap();
        let mut out = vec![options.get_props()];
        out.extend(options.dict_size.to_le_bytes());
        out.extend(writer.finish().unwrap());
        out
    };
    let wide = |out: &mut Vec<u8>, text: &str| {
        out.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    };
    let (mut list, mut data) = (Vec::new(), Vec::new());
    put(&mut list, texts.len() as i32);
    for (name, key, bytes) in texts {
        let packed = pack(bytes);
        wide(&mut list, name);
        for part in [data.len(), bytes.len(), packed.len()] {
            put(&mut list, part as i32);
        }
        list.push(*key);
        data.extend(packed);
    }
    list.push(keys.len() as u8);
    keys.iter().for_each(|key| wide(&mut list, key));
    let packed = pack(&list);
    let mut out = b"CTMD\x02".to_vec();
    for part in [list.len(), packed.len()] {
        put(&mut out, part as i32);
    }
    out.extend(packed);
    put(&mut out, data.len() as i32);
    out.extend(data);
    out
}

#[test]
fn texts_change_by_their_number_one_mod_after_the_other() {
    let shipped = with_table();
    assert_eq!(
        shown(&Package::read("BioA_Lvl", shipped.clone().into()).unwrap()),
        ["5 1 ab", "9 0 -", "-3 1 b"]
    );
    let target = "ME1/BioGame/CookedPCConsole/BioA_Lvl.pcc";
    let (talk, other) = ("BioA_Lvl.talk_D.tlk.xml", "BioA_Lvl.gone_D.tlk.xml");
    let effects = [
        effect("a", target, "talk_D.tlk", &[talk, other]),
        effect("b", target, "talk_D.tlk", &[talk]),
    ];
    let first = [(5, "\"Élan &amp; l\u{1F600}\"\r\nb"), (7, "new")];
    let second = [(7, "newer"), (9, "never shown"), (2, "")];
    let files = vec![
        (format!("a:{talk}"), texts_xml(&first)),
        (format!("a:{other}"), texts_xml(&first)),
        (format!("b:{talk}"), texts_xml(&second)),
        // A game's package no text asks for.
        ("game:Game/ME1/SFXGame.pcc".to_owned(), b"no".to_vec()),
    ];
    let made = make(&effects, Some(shipped.clone()), files).unwrap();
    assert_eq!(made.partly.unwrap().inputs.len(), 1);
    let Content::Parts(parts) = made.content else {
        panic!("a package is made part by part");
    };
    let merged = Package::read("BioA_Lvl", parts.file(&shipped).unwrap().into()).unwrap();
    assert_eq!(
        shown(&merged),
        [
            "2 1 ",
            "5 1 \"Élan & l\u{1F600}\"\nb",
            "7 1 newer",
            "9 0 -",
            "-3 1 b"
        ]
    );
    let table = merged.find_export("talk_D.tlk").unwrap();
    let list = Object::open(&merged, table).unwrap().list;
    assert_eq!(list.int("m_nHashTableSize"), Some(5));
    assert_eq!(list.int("LanguageRef"), Some(7));
}

#[test]
fn packed_texts_apply_as_far_as_the_merge_names_them() {
    let name = "BioA_Lvl.talk_D.tlk.xml";
    let packed = packed_texts(
        &[
            (name, 0xFF, texts_xml(&[(5, "always")])),
            (name, 0, texts_xml(&[(5, "picked")])),
        ],
        &["More"],
    );
    let list = texts::list(&packed).unwrap();
    assert_eq!(list[0].key, None);
    assert_eq!(list[1].key.as_deref(), Some("More"));
    let ranges = [
        (0, texts::list_end(&packed).unwrap()),
        (list[0].offset, list[0].length),
    ];
    let parts = ranges.map(|(offset, length)| {
        format!(r#"{{"member":"t.m3za","offset":{offset},"length":{length}}}"#)
    });
    let target = "ME1/BioGame/DLC/DLC_MOD_A/CookedPCConsole/LVL/BioA_Lvl.pcc";
    let effect = effect("a", target, "talk_D.tlk", &["t.m3za"]);
    let effect = effect.replace("}", &format!(r#","parts":[{}]}}"#, parts.join(",")));
    let mut files: Vec<(String, Vec<u8>)> = { ranges.iter() }
        .map(|&(offset, length)| {
            let bytes = packed[offset as usize..][..length as usize].to_vec();
            (format!("a:t.m3za@{offset}"), bytes)
        })
        .collect();
    // What the plane of the DLC folders gives.
    let game = "game:Game/ME1/BioGame/DLC/DLC_MOD_B/CookedPCConsole/a.m3to";
    files.push((game.to_owned(), b"{}".to_vec()));
    let made = make(&[effect], Some(with_table()), files.clone()).unwrap();
    let Content::Parts(parts) = made.content else {
        panic!("a package is made part by part");
    };
    let merged = parts.file(&with_table()).unwrap();
    let merged = Package::read("BioA_Lvl", merged.into()).unwrap();
    assert_eq!(shown(&merged), ["5 1 always", "9 0 -", "-3 1 b"]);
    let inputs = files.split_off(2);
    assert_eq!(same(&made.partly.unwrap().told, inputs), Ok(true));
}
