//! Compares the texts a real mod for the first game puts in its packages with what Mod
//! Manager made of the same.
//!
//! ```sh
//! TEXTS_MOD=<the mod's folder> TEXTS_GAME=<the game as shipped> TEXTS_MADE=<the game
//! after Mod Manager> cargo test --release -p umodm-package-mele -- --ignored real_texts \
//! --nocapture
//! ```

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use super::package::Package;
use super::texts::{self, Text};
use super::transform::{apply, stem};
use crate::compile::{Mod, compile};
use crate::merges::Starts;

fn folder(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("{name} names no folder")))
}

/// The files of `folder`, by their paths there.
fn files(folder: &Path, above: &str, out: &mut HashMap<String, Vec<u8>>) {
    for entry in fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        let path = format!("{above}{}", entry.file_name().to_str().unwrap());
        if entry.file_type().unwrap().is_dir() {
            files(&entry.path(), &format!("{path}/"), out);
        } else {
            out.insert(path, fs::read(entry.path()).unwrap());
        }
    }
}

fn compiled(mod_files: &HashMap<String, Vec<u8>>) -> Mod {
    let mut paths: Vec<String> = mod_files.keys().cloned().collect();
    paths.sort();
    let read = |path: &str| mod_files.get(path).map(Vec::as_slice);
    let starts = Starts {
        sizes: &|path| mod_files[path].len() as u64,
        read: &read,
        wanted: RefCell::default(),
    };
    compile(&paths, &read, &starts).unwrap().unwrap()
}

/// Every table of a package, by its path in lower case.
fn tables(file: &str, bytes: Vec<u8>) -> BTreeMap<String, Vec<Text>> {
    let package = Package::read(file, bytes.into()).unwrap();
    let all = (1..=package.exports.len() as i32)
        .filter(|&index| package.class_name(index) == "BioTlkFile");
    all.map(|index| {
        (
            package.path(index).to_lowercase(),
            texts::table(&package, index).unwrap(),
        )
    })
    .collect()
}

fn shown(text: Option<&Text>) -> String {
    let Some(text) = text else {
        return "missing".into();
    };
    let letters = text.letters.as_deref().map(String::from_utf16_lossy);
    format!("flags {} {letters:?}", text.flags)
}

#[test]
#[ignore = "reads the game that TEXTS_GAME names"]
fn real_texts() {
    let [from, game, made] = ["TEXTS_MOD", "TEXTS_GAME", "TEXTS_MADE"].map(folder);
    let mut mod_files = HashMap::new();
    files(&from, "", &mut mod_files);
    let of = compiled(&mod_files);
    println!("notes: {:?}", of.notes);
    let merges = of.merges.iter().filter(|merge| !merge.parts.is_empty());
    let (mut packages, mut same_packages) = (0, 0);
    let (mut all, mut same, mut touched, mut same_touched) = (0, 0, 0, 0);
    for merge in merges {
        let target = merge.target.strip_prefix("game:").unwrap();
        let own = of.files.iter().find(|file| file.to == merge.target);
        let prior = match own {
            Some(own) => mod_files[&own.file].clone(),
            None => fs::read(game.join(target)).unwrap(),
        };
        let inputs = merge.parts.iter().map(|part| {
            let bytes = &mod_files[&part.member][part.offset as usize..][..part.length as usize];
            (format!("a:{}@{}", part.member, part.offset), bytes.to_vec())
        });
        let mut effect = serde_json::to_value(merge).unwrap();
        effect["src"] = "a".into();
        let ours = apply(&[effect.to_string()], Some(&prior), inputs.collect()).unwrap();
        let name = stem(target);
        let (before, ours) = (tables(name, prior), tables(name, ours));
        let theirs = tables(name, fs::read(made.join(target)).unwrap());
        packages += 1;
        let mut matches = true;
        let records: Vec<String> = merge
            .records
            .iter()
            .map(|path| path.to_lowercase())
            .collect();
        for path in records.iter().filter(|path| !ours.contains_key(*path)) {
            println!("{target} has no {path}");
        }
        for (path, ours) in &ours {
            let changed = records.contains(path);
            let equal = theirs.get(path) == Some(ours);
            all += 1;
            same += u32::from(equal);
            touched += u32::from(changed);
            same_touched += u32::from(changed && equal);
            if !changed {
                assert!(before[path] == *ours, "{target}: {path} changed");
            }
            if equal {
                continue;
            }
            matches = false;
            println!("{target}: {path} differs (changed by the mod: {changed})");
            let theirs = theirs.get(path).map_or(&[][..], Vec::as_slice);
            let of = |texts: &[Text], id| texts.iter().find(|text| text.id == id).cloned();
            let mut ids: Vec<i32> = ours.iter().chain(theirs).map(|text| text.id).collect();
            ids.sort_unstable();
            ids.dedup();
            for id in ids {
                let [was, our, their] = [&before[path][..], ours, theirs].map(|t| of(t, id));
                if our != their {
                    println!("  {id}: shipped {}", shown(was.as_ref()));
                    println!("  {id}: ours    {}", shown(our.as_ref()));
                    println!("  {id}: theirs  {}", shown(their.as_ref()));
                }
            }
        }
        for path in theirs.keys().filter(|path| !ours.contains_key(*path)) {
            matches = false;
            println!("{target}: only theirs has {path}");
        }
        same_packages += u32::from(matches);
    }
    println!(
        "{same_packages} of {packages} packages match; {same} of their {all} tables, \
         {same_touched} of the {touched} the mod changes"
    );
}
