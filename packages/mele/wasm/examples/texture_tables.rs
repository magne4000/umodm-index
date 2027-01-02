//! Writes `data/le1.textures` and the two others: every texture of the games' own
//! packages (`merge::known`). Run by hand on an installation without mods:
//!
//! ```sh
//! cargo run --release -p umodm-package-mele --example texture_tables -- \
//!   "…/Mass Effect Legendary Edition/Game" packages/mele/wasm/data
//! ```

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use umodm_package_mele::mem;
use umodm_package_mele::merge::known::{self, Row};
use umodm_package_mele::merge::oodle::Decoder;
use umodm_package_mele::merge::package::{Game, Package, Reader};
use umodm_package_mele::merge::props::{self, Tag};
use umodm_package_mele::merge::textures::FORMATS;
use umodm_package_mele::merge::types::Types;

/// The textures found, by their paths in lower case and their numbers.
type Found = Mutex<BTreeMap<(String, u32), Row>>;
/// The number of each image of the texture files that was read.
type Sums = Mutex<HashMap<(String, u32), u32>>;

fn main() {
    let mut args = std::env::args().skip(1).map(PathBuf::from);
    let (Some(game), Some(into)) = (args.next(), args.next()) else {
        panic!("give the folder Game of an installation, and where to write");
    };
    for n in 1..=3 {
        let rows: Vec<Row> = scan(&game.join(format!("ME{n}/BioGame")))
            .into_inner()
            .unwrap()
            .into_values()
            .collect();
        let plain = known::write(&rows);
        let options = lzma_rust2::LzmaOptions::with_preset(9);
        let size = Some(plain.len() as u64);
        let mut packed = lzma_rust2::LzmaWriter::new_use_header(Vec::new(), &options, size)
            .expect("the options are valid");
        packed.write_all(&plain).expect("a vector takes it all");
        let packed = packed.finish().expect("a vector takes it all");
        println!("ME{n}: {} textures, {} bytes", rows.len(), packed.len());
        fs::write(into.join(format!("le{n}.textures")), packed).expect("the folder is there");
    }
}

fn files(folder: &Path, into: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).expect("the folder is there") {
        let path = entry.expect("the folder is read").path();
        if path.is_dir() {
            files(&path, into);
        } else {
            into.push(path);
        }
    }
}

fn scan(folder: &Path) -> Found {
    let mut all = Vec::new();
    files(folder, &mut all);
    let of = |kind: &str| {
        let is = |path: &&PathBuf| {
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(kind))
        };
        all.iter().filter(is).cloned().collect::<Vec<PathBuf>>()
    };
    let caches: HashMap<String, PathBuf> = of("tfc")
        .into_iter()
        .filter_map(|path| Some((path.file_stem()?.to_string_lossy().to_lowercase(), path)))
        .collect();
    let packages = of("pcc");
    let (next, found, sums) = (AtomicUsize::new(0), Found::default(), Sums::default());
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while let Some(path) = packages.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let file = path.file_stem().unwrap_or_default().to_string_lossy();
                    let bytes = fs::read(path).expect("the package is read");
                    let package = Package::read(&file, Rc::new(bytes)).expect("it is a package");
                    for index in 1..=package.exports.len() as i32 {
                        let class = package.class_name(index);
                        if !class.ends_with("Texture2D") && class != "TextureFlipBook" {
                            continue;
                        }
                        // One without an image has nothing to replace.
                        let Ok(row) = texture(&package, index, &caches, &sums) else {
                            continue;
                        };
                        // The loader's own limit.
                        if row.path.len() < 255 {
                            let key = (row.path.to_lowercase(), row.crc);
                            found.lock().unwrap().entry(key).or_insert(row);
                        }
                    }
                }
            });
        }
    });
    found
}

fn texture(
    package: &Package,
    index: i32,
    caches: &HashMap<String, PathBuf>,
    sums: &Sums,
) -> Result<Row, String> {
    let data = package.data(index)?;
    let from = props::start(package, index, &data, Some(&Types::default()))?;
    let (tags, end) = props::tags(package, &data, from)?;
    let tag = |name: &str| tags.iter().find(|tag| tag.name.is(name));
    let name = |tag: &Tag| -> Result<String, String> {
        let mut r = Reader::new(&data, tag.value);
        Ok(package.name([r.i32()?, r.i32()?]).to_string())
    };
    let format = name(tag("Format").ok_or("no format")?)?;
    let format = FORMATS.iter().position(|known| **known == *format);
    let mut r = Reader::new(&data, end);
    if package.game != Game::Le3 {
        r.take(16)?;
    }
    let (mut top, mut images) = (None, 0);
    for _ in 0..r.count()? {
        let (storage, size, packed) = (r.i32()?, r.count()?, r.i32()?);
        let place = r.u32()?;
        let own = match storage & 1 {
            0 => Some(r.take(packed as usize)?),
            _ => None,
        };
        let (width, height) = (r.i32()?, r.i32()?);
        if storage == 0x21 {
            continue;
        }
        images += 1;
        if top.is_some() {
            continue;
        }
        let crc = match own {
            Some(own) => mem::number(own),
            None => {
                let cache = name(tag("TextureFileCacheName").ok_or("no texture file")?)?;
                let key = (cache.to_lowercase(), place);
                let known = sums.lock().unwrap().get(&key).copied();
                match known {
                    Some(crc) => crc,
                    None => {
                        let file = caches.get(&key.0).ok_or("its texture file is missing")?;
                        let crc = mem::number(&read(file, place, packed as usize, size)?);
                        sums.lock().unwrap().insert(key, crc);
                        crc
                    }
                }
            }
        };
        top = Some((crc, width, height));
    }
    let (crc, width, height) = top.ok_or("no image")?;
    let path = package.path(index);
    Ok(Row {
        crc,
        path: match package.is_forced(index) {
            true => path,
            false => format!("{}.{path}", package.file),
        },
        format: format.ok_or("its format is not known")? as u8,
        srgb: tag("SRGB").is_none_or(|tag| data[tag.value] != 0),
        single: images == 1,
        width: width as u16,
        height: height as u16,
    })
}

/// An image in the texture file `file`.
fn read(file: &Path, place: u32, packed: usize, size: usize) -> Result<Vec<u8>, String> {
    let read = || {
        let mut file = File::open(file)?;
        file.seek(SeekFrom::Start(place.into()))?;
        let mut bytes = vec![0; packed];
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    };
    let bytes = read().map_err(|error: std::io::Error| error.to_string())?;
    let mut r = Reader::new(&bytes, 4);
    let block = r.count()?;
    r.take(8)?;
    let blocks = (0..size.div_ceil(block)).map(|_| Ok((r.count()?, r.count()?)));
    let blocks = blocks.collect::<Result<Vec<_>, String>>()?;
    let (mut decoder, mut out) = (Decoder::new(), Vec::with_capacity(size));
    for (packed, size) in blocks {
        out.extend(decoder.block(r.take(packed)?, size)?);
    }
    Ok(out)
}
