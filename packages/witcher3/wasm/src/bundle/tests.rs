use super::*;

/// A made-up text whose Doboz form has a match of every kind.
const SAMPLE: &str = "Sphinx of black quartz, judge my vow! 0123456789 \
    BCDEFGHIJKLMNOPQRTUVWXYZ @$%&/()[]{}#~\ncat?cat*bla^judge my vow|0123456789 \
    BCDEFGHIJKLMNOP+============================================================\nthe end\n";

/// [`SAMPLE`] as Doboz itself packs it.
const DOBOZ: &[u8] = b"\x00\xd1\x8d\x00\x00\x00\x80Sphinx of black quartz, judge m\
    \x00\x00\x00\x80y vow! 0123456789 BCDEFGHIJKLMN\x00\x00\x00\xc0OPQRTUVWXYZ @$%&/()[]{}#~\ncat?\
    \x10*\x01\x00\x80*Y\x01^&\x13|\xbbK\x00+=\xc7\t\x00\x00\nthe end\n\x00\x00\x00\x00";

const VERSIONS: [Version; 2] = [Version::V3, Version::V5];

fn pack(compression: u32, bytes: &[u8]) -> Vec<u8> {
    match compression {
        0 => bytes.to_vec(),
        1 => miniz_oxide::deflate::compress_to_vec_zlib(bytes, 6),
        2 => snap::raw::Encoder::new().compress_vec(bytes).unwrap(),
        3 => {
            assert_eq!(bytes, SAMPLE.as_bytes());
            DOBOZ.to_vec()
        }
        _ => lz4_flex::block::compress(bytes),
    }
}

/// Where a row has the size unpacked, the CRC-32 and the compression.
fn places(version: Version) -> [usize; 3] {
    match version {
        Version::V3 => [0x114, 0x138, 0x13C],
        Version::V5 => [0x118, 0x120, 0x124],
    }
}

/// A bundle of files packed each in its way, sorted by path already.
fn packed(version: Version, files: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let data: Vec<(String, Vec<u8>)> = (files.iter())
        .map(|(path, bytes, compression)| ((*path).to_owned(), pack(*compression, bytes)))
        .collect();
    let mut bundle = write(version, &data).unwrap();
    for (index, (_, bytes, compression)) in files.iter().enumerate() {
        let numbers = [bytes.len() as u32, crc32(bytes), *compression];
        for (place, number) in places(version).into_iter().zip(numbers) {
            put(&mut bundle, 0x20 + index * version.row() + place, number);
        }
    }
    bundle
}

/// A bundle with [`SAMPLE`] packed in every way.
fn every_way(version: Version) -> Vec<u8> {
    let paths = [
        "a\\0.xml",
        "a\\1.xml",
        "a\\2.xml",
        "b\\3.xml",
        "b\\c\\4.xml",
        "d5.xml",
    ];
    let files: Vec<_> = (paths.iter().zip(0..))
        .map(|(path, compression)| (*path, SAMPLE.as_bytes(), compression))
        .collect();
    packed(version, &files)
}

fn put(bytes: &mut [u8], at: usize, number: u32) {
    bytes[at..at + 4].copy_from_slice(&number.to_le_bytes());
}

fn numbers(numbers: &[u32]) -> Vec<u8> {
    numbers.iter().flat_map(|it| it.to_le_bytes()).collect()
}

fn file(path: &str, bytes: &[u8]) -> (String, Vec<u8>) {
    (path.to_owned(), bytes.to_vec())
}

fn bytes_of(entry: &Entry, bundle: &[u8]) -> Vec<u8> {
    let at = entry.offset as usize;
    unpack(entry, &bundle[at..at + entry.packed as usize]).unwrap()
}

/// A row of the table: the path, no hash, and what comes after.
fn row(path: &str, rest: &[u32]) -> Vec<u8> {
    let mut row = path.as_bytes().to_vec();
    row.resize(0x110, 0);
    row.extend(numbers(rest));
    row
}

#[test]
fn a_bundle_is_read_by_range_as_it_was_written() {
    let files = [
        file("gameplay\\items\\b.xml", SAMPLE.as_bytes()),
        file("Gameplay\\A.csv", b"x;y"),
        file("gameplay/items/c.xml", &[7; 16]),
        file("empty.xml", b""),
    ];
    for version in VERSIONS {
        let bundle = write(version, &files).unwrap();
        let header = header(&bundle[..HEADER as usize]).unwrap();
        assert_eq!(header.version, version);
        let end = HEADER as usize + header.table as usize;
        let entries = table(&header, &bundle[HEADER as usize..end]).unwrap();
        assert_eq!(entries, entries_of(&bundle).unwrap());
        let read: Vec<_> = (entries.iter())
            .map(|entry| (entry.path.clone(), bytes_of(entry, &bundle)))
            .collect();
        let wanted = [
            files[1].clone(),
            files[0].clone(),
            file("gameplay\\items\\c.xml", &[7; 16]),
        ];
        assert_eq!(read, wanted);
        for entry in &entries {
            assert_eq!(entry.crc, crc32(&bytes_of(entry, &bundle)));
            assert_eq!(entry.offset % 16, 0);
        }

        let mut turned = files.clone();
        turned.reverse();
        assert_eq!(write(version, &turned).unwrap(), bundle);
    }
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn version_3_is_laid_out_as_the_games_own() {
    let bundle = write(
        Version::V3,
        &[file("b.xml", b"<b>2</b>"), file("a\\A.csv", b"x;y")],
    );
    let mut wanted = [
        b"POTATO70".to_vec(),
        numbers(&[4128, 32, 640, 0x0001_0003, 0x1313_1300, 0x1313_1313]),
        row(
            "a\\A.csv",
            &[0, 3, 3, 4096, 0, 0, 0, 0, 0, 0, crc32(b"x;y"), 0],
        ),
        row(
            "b.xml",
            &[0, 8, 8, 4112, 0, 0, 0, 0, 0, 0, crc32(b"<b>2</b>"), 0],
        ),
    ]
    .concat();
    wanted.resize(4096, 0);
    wanted.extend(b"x;y");
    wanted.resize(4112, 0);
    wanted.extend(b"<b>2</b>");
    wanted.resize(4128, 0);
    assert!(bundle.unwrap() == wanted);
}

#[test]
fn version_5_is_laid_out_as_the_games_own_packer_does() {
    let bundle = write(
        Version::V5,
        &[file("b.xml", b"<b>2</b>"), file("a\\A.csv", b"x;y")],
    );
    let mut wanted = [
        b"POTATO70".to_vec(),
        numbers(&[672, 0, 608]),
        // Where the data starts has 4 bytes from the 0x16th on.
        vec![5, 0, 0x80, 2, 0, 0, 0, 0, 0, 0, 0, 0],
        row("a\\A.csv", &[640, 0, 3, 3, crc32(b"x;y"), 0, 0, 0]),
        row("b.xml", &[656, 0, 8, 8, crc32(b"<b>2</b>"), 0, 0, 0]),
        b"x;y".to_vec(),
    ]
    .concat();
    wanted.resize(656, 0);
    wanted.extend(b"<b>2</b>");
    assert!(bundle.unwrap() == wanted);
}

/// As the modkit's own for a mod of one file, whose bundle says it is longer than
/// it is.
#[test]
fn a_list_of_version_6_has_every_table() {
    let sword = "gameplay\\items\\Sword.xml";
    let mut bundle = packed(
        Version::V3,
        &[("a.xml", b"<a/>", 0), (sword, SAMPLE.as_bytes(), 5)],
    );
    put(&mut bundle, 0x08, 0x3000);
    let size = SAMPLE.len() as u32;
    let packed = pack(5, SAMPLE.as_bytes()).len() as u32;
    let strings = "\0blob0.bundle\0a.xml\0gameplay\\items\\Sword.xml\0\
        \0gameplay\0items\0a.xml\0Sword.xml\0";
    let wanted = [
        b"\x03VTM".to_vec(),
        numbers(&[6, packed, size]),
        // 77 bytes: 13, and 1 times 64.
        vec![0x40 | 13, 1],
        strings.as_bytes().to_vec(),
        // The files.
        vec![3],
        numbers(&[0; 8]),
        numbers(&[14, 0, 4, 4, 1, 0, 0, 0]),
        numbers(&[20, 0, packed, size, 2, 5, 0, 0]),
        // Where they are.
        vec![3],
        numbers(&[0; 5]),
        numbers(&[1, 1, 4096, 4, 0]),
        numbers(&[2, 1, 4112, packed, 0]),
        // The bundle, then no buffers.
        vec![2],
        numbers(&[0; 6]),
        numbers(&[1, 1, 2, 0x3000 - 672, 672, 0]),
        vec![0x80],
        // The folders: the root, gameplay, items.
        vec![3],
        numbers(&[45, 0, 46, 0, 55, 1]),
        // Each file's folder and name.
        vec![2],
        numbers(&[1, 0, 61, 2, 2, 67]),
        // The hashes, sorted: that of the second file is the lower one.
        vec![2],
        numbers(&[0x69E2_63F7, 0xC20C_2F5B, 2, 0]),
        numbers(&[0x92C2_5F7B, 0xE7B1_74B5, 1, 0]),
    ]
    .concat();
    let store = store(Version::V3, "blob0.bundle", &bundle).unwrap();
    assert_eq!(store, wanted);
}

/// The files of the case `mixed-case` in the tests of W3Bundle (MIT), which has
/// the SHA-256 of what `wcc_lite`, the game's own tool, makes of them. The sum
/// here is the CRC-32 of the list with that SHA-256.
#[test]
fn a_list_of_version_7_is_the_games_own_tools_to_the_byte() {
    // The files are texts of 128 bytes, and these the lengths the tool packs them
    // to; the list has only the lengths.
    let files = [
        ("d\\f000.txt", 39),
        ("d\\f001.txt", 44),
        ("d\\f002.txt", 44),
        ("d\\f003.txt", 44),
        ("d\\f004.txt", 44),
        ("d\\f005.txt", 44),
        ("d\\Mixed_OLD.txt", 46),
        ("Upper\\Sub\\File.TXT", 46),
    ]
    .map(|(path, packed)| (path.to_owned(), vec![0; packed]));
    let mut bundle = write(Version::V5, &files).unwrap();
    for index in 0..files.len() {
        let row = 0x20 + index * Version::V5.row();
        let [size, _, compression] = places(Version::V5).map(|place| row + place);
        put(&mut bundle, size, 128);
        put(&mut bundle, compression, 5);
    }
    let store = store(Version::V5, "blob0.bundle", &bundle).unwrap();
    assert_eq!((store.len(), crc32(&store)), (961, 0xD9F0_8D9F));
}

#[test]
fn a_file_is_listed_by_the_hash_of_its_path_without_the_case() {
    // The first is FNV-1a's own test, the others are wcc_lite's.
    for (path, hash) in [
        ("a", 0xAF63_DC4C_8601_EC8C_u64),
        ("Dir\\f0.txt", 0x4A5F_1CBD_5B9E_8C58),
        ("dir\\F0.TXT", 0x4A5F_1CBD_5B9E_8C58),
        ("\u{DC}Dir\\\u{C4}.txt", 0x16E2_6955_C8AB_43FE),
    ] {
        for version in VERSIONS {
            let bundle = write(version, &[file(path, b"1")]).unwrap();
            let store = store(version, "blob0.bundle", &bundle).unwrap();
            let end = [&hash.to_le_bytes()[..], &numbers(&[1, 0])].concat();
            assert!(store.ends_with(&end), "{path}");
        }
    }
}

#[test]
fn a_file_packed_in_any_way_is_unpacked() {
    for version in VERSIONS {
        let bundle = every_way(version);
        let entries = entries_of(&bundle).unwrap();
        for (entry, compression) in entries.iter().zip(0..) {
            assert_eq!(entry.compression, compression);
            assert_eq!(bytes_of(entry, &bundle), SAMPLE.as_bytes(), "{compression}");
            let mut edited = entry.clone();
            edited.crc ^= 1;
            assert_eq!(bytes_of(&edited, &bundle), SAMPLE.as_bytes());
        }
    }
}

#[test]
fn a_file_kept_as_it_is_is_read_whatever_its_row_says() {
    let bundle = write(Version::V3, &[file("a.xml", SAMPLE.as_bytes())]).unwrap();
    let mut entry = entries_of(&bundle).unwrap().remove(0);
    entry.compression = 5;
    assert_eq!(bytes_of(&entry, &bundle), SAMPLE.as_bytes());

    // Doboz too keeps what it cannot shrink, here with sizes of 2 bytes.
    let kept = b"\x88\x03\x00\x08\x00abc";
    (entry.size, entry.packed, entry.compression) = (3, 8, 3);
    assert_eq!(unpack(&entry, kept).unwrap(), b"abc");
}

#[test]
fn what_is_not_a_bundle_or_is_cut_is_refused() {
    for version in VERSIONS {
        let bundle = every_way(version);
        for length in 0..bundle.len() - 16 {
            assert!(entries_of(&bundle[..length]).is_err(), "{length}");
        }
        let table = 0x20..0x20 + 6 * version.row();
        assert!(
            super::table(
                &header(&bundle).unwrap(),
                &bundle[table.start..table.end - 1]
            )
            .is_err()
        );

        let with = |at: usize, number: u32| {
            let mut bundle = bundle.clone();
            put(&mut bundle, at, number);
            bundle
        };
        for bad in [
            with(0, 0),
            // Another version, and a table that ends inside a row.
            with(0x14, 4),
            with(0x10, 6 * version.row() as u32 - 1),
            with(0x10, u32::MAX),
        ] {
            assert!(entries_of(&bad).is_err());
            assert!(store(version, "blob0.bundle", &bad).is_err());
        }
        let offset = if version == Version::V3 { 0x11C } else { 0x110 };
        assert!(entries_of(&with(0x20 + offset, u32::MAX)).is_err());
    }
}

#[test]
fn a_path_outside_the_game_is_refused() {
    let bundle = write(Version::V5, &[file("a.xml", b"1")]).unwrap();
    let named = |path: &[u8]| {
        let mut bundle = bundle.clone();
        bundle[0x20..0x120].fill(0);
        bundle[0x20..0x20 + path.len()].copy_from_slice(path);
        entries_of(&bundle).map(|entries| entries[0].path.clone())
    };
    for path in [
        "",
        "..",
        ".",
        "\\a",
        "/a",
        "C:\\a",
        "C:a",
        "\\\\pc\\a",
        "a\\..\\b",
        "a/../b",
        "a\\\\b",
        "a\\",
        "..\\a",
        "a\\.\\b",
    ] {
        assert!(named(path.as_bytes()).is_err(), "{path}");
        for version in VERSIONS {
            assert!(write(version, &[file(path, b"1")]).is_err(), "{path}");
        }
    }
    assert_eq!(named(b"a..b\\c.xml").unwrap(), "a..b\\c.xml");
    assert_eq!(named(b"caf\xE9.xml").unwrap(), "caf\u{E9}.xml");
    // One that fills its place has no zero after it.
    assert_eq!(named(&[b'a'; 0x100]).unwrap(), "a".repeat(0x100));
}

#[test]
fn a_file_that_does_not_unpack_to_its_size_is_refused() {
    let bundle = every_way(Version::V5);
    for entry in entries_of(&bundle).unwrap() {
        let at = entry.offset as usize;
        let packed = &bundle[at..at + entry.packed as usize];
        assert!(unpack(&entry, &packed[1..]).is_err());
        // The biggest would take 4 GiB if it were believed.
        for size in [0, 1, entry.size - 1, entry.size + 1, 200 << 20, u32::MAX] {
            let entry = Entry {
                size,
                ..entry.clone()
            };
            assert!(unpack(&entry, packed).is_err(), "{} {size}", entry.path);
        }
        let entry = Entry {
            compression: 6,
            crc: 0,
            ..entry
        };
        assert!(unpack(&entry, packed).unwrap_err().contains("unknown"));
    }
}

#[test]
fn a_bundle_the_game_could_not_read_is_not_written() {
    let long = |length: usize| [file(&"a".repeat(length), b"1")];
    for version in VERSIONS {
        assert!(write(version, &long(255)).is_ok());
        assert!(write(version, &long(256)).is_err());
        assert!(write(version, &[file("a\0b", b"1")]).is_err());
        let twice = [
            file("a\\B.xml", b"1"),
            file("c", b"1"),
            file("A/b.xml", b"2"),
        ];
        assert!(write(version, &twice).is_err());
    }
    let bundle = write(Version::V3, &[file("a.w2mesh.1.Buffer", b"1")]).unwrap();
    assert!(store(Version::V3, "blob0.bundle", &bundle).is_err());
    let bundle = write(Version::V3, &[file("a.xml", b"1")]).unwrap();
    assert!(store(Version::V5, "blob0.bundle", &bundle).is_err());
}

/// Damages good bundles at random, always the same way: nothing may panic, and
/// what is still read has the size its row says.
#[test]
fn a_damaged_bundle_never_panics() {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = |under: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % under as u64) as usize
    };
    let (mut read, mut refused) = (0, 0);
    for version in VERSIONS {
        let bundle = every_way(version);
        let entries = entries_of(&bundle).unwrap();
        for _ in 0..3000 {
            let mut damaged = bundle.clone();
            for _ in 0..=random(3) {
                // The numbers of a row, the header, or anywhere.
                let at = match random(4) {
                    0 => random(0x20),
                    1 => random(bundle.len()),
                    _ => 0x20 + random(entries.len()) * version.row() + 0x110 + random(0x20),
                };
                damaged[at] = [0, 0xFF, random(256) as u8][random(3)];
            }
            if random(8) == 0 {
                damaged.truncate(random(bundle.len()));
            }
            let _ = store(version, "blob0.bundle", &damaged);
            let _ = entries_of(&damaged);
            let Ok(header) = header(&damaged) else {
                continue;
            };
            for entry in table(&header, &damaged[0x20..]).unwrap_or_default() {
                let start = usize::try_from(entry.offset).unwrap();
                let end = start.saturating_add(entry.packed as usize);
                match unpack(&entry, damaged.get(start..end).unwrap_or_default()) {
                    Ok(bytes) => {
                        assert_eq!(bytes.len(), entry.size as usize);
                        read += 1;
                    }
                    Err(_) => refused += 1,
                }
            }
        }
        for _ in 0..20_000 {
            let mut entry = entries[1 + random(5)].clone();
            let at = entry.offset as usize;
            let mut packed = bundle[at..at + entry.packed as usize].to_vec();
            for _ in 0..=random(3) {
                let at = random(packed.len());
                packed[at] = [0, 0xFF, random(256) as u8][random(3)];
            }
            packed.truncate(packed.len() - random(4).saturating_sub(2) * random(packed.len()));
            entry.packed = packed.len() as u32;
            if let Ok(bytes) = unpack(&entry, &packed) {
                assert_eq!(bytes.len(), entry.size as usize);
                read += 1;
            } else {
                refused += 1;
            }
        }
    }
    assert!(read > 1000 && refused > 1000, "{read} {refused}");
}
