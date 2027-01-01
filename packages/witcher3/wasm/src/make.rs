//! Makes the files of the mods' merges: a script, an archive of XML with the list the
//! game finds its files with, or one of the game's menus.

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;

use crate::bundle::{self, Entry};
use crate::merge::{Kind, merge};
use crate::mod_file::kind;
use crate::tell::{Part, SCRIPTS, XML};
use crate::text::{decode, encode};

/// The name of the archive of merged files.
const BUNDLE: &str = "blob0.bundle";

/// A `merge_package` effect (SPEC §7).
#[derive(Debug, Deserialize)]
pub struct Effect {
    pub src: String,
    pub target: String,
    #[serde(default)]
    pub records: Vec<String>,
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub parts: Vec<Part>,
}

/// The files the merges read, by the name each has.
pub type Inputs<'a> = [(&'a str, &'a [u8])];

/// The file `effects`, merges into one target in the order the mods apply, make of
/// `prior`, what the game has there. `left` hears of what was left out of it.
pub fn make(
    effects: &[Effect],
    prior: Option<&[u8]>,
    inputs: &Inputs<'_>,
    left: &mut dyn FnMut(String),
) -> Result<Vec<u8>, String> {
    let target = &effects.first().ok_or("nothing to merge")?.target;
    let ending = target.rsplit_once('.').map_or("", |(_, ending)| ending);
    match ending.to_ascii_lowercase().as_str() {
        "ws" => script(effects, inputs, left),
        "bundle" => archive(effects, inputs, left),
        "store" => {
            let made = inputs.iter().find(|(name, _)| name.ends_with(BUNDLE));
            let (_, made) = made.ok_or("the archive it lists is missing")?;
            bundle::store(bundle::header(made)?.version, BUNDLE, made)
        }
        "xml" => {
            let prior = prior.ok_or("the game's own menu is missing")?;
            let texts = members(effects, inputs)?;
            Ok(merged(prior, &texts, Kind::Menu, left))
        }
        _ => Err(format!("{target} is no file that merges")),
    }
}

/// The files `effects` read, one each, in their order.
fn members<'a>(effects: &[Effect], inputs: &Inputs<'a>) -> Result<Vec<&'a [u8]>, String> {
    let of = |effect: &Effect| {
        let member = effect.members.first().ok_or("a merge names no file")?;
        let name = format!("{}:{member}", effect.src);
        let file = inputs.iter().find(|(own, _)| *own == name);
        file.map(|(_, bytes)| *bytes)
            .ok_or(format!("{name} is missing"))
    };
    effects.iter().map(of).collect()
}

/// The game's `base` with what each of `files`, copies of it, changes, written as the
/// game's is.
fn merged(base: &[u8], files: &[&[u8]], kind: Kind, left: &mut dyn FnMut(String)) -> Vec<u8> {
    let (base, encoding) = decode(base);
    let texts: Vec<String> = files.iter().map(|bytes| decode(bytes).0).collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    encode(&merge(&base, &texts, kind, left), encoding)
}

fn script(
    effects: &[Effect],
    inputs: &Inputs<'_>,
    left: &mut dyn FnMut(String),
) -> Result<Vec<u8>, String> {
    let is_under = |name: &str, folder: &str| {
        let start = name.get(..folder.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(folder))
    };
    let base = inputs.iter().find(|(name, _)| is_under(name, SCRIPTS));
    let settings = inputs
        .iter()
        .find(|(name, _)| name.ends_with(":mods.settings"));
    let order = settings.map_or_else(String::new, |(_, bytes)| decode(bytes).0);
    let mut files = theirs(inputs, &order);
    files.extend(members(effects, inputs)?);
    match base {
        Some((_, base)) => Ok(merged(base, &files, Kind::Script, left)),
        // The game has none: the last is the one it reads.
        None => Ok(files.last().map_or_else(Vec::new, |file| file.to_vec())),
    }
}

/// The files of the player's own mods among `inputs`, the one the game reads last:
/// `order` is his `mods.settings`. A mod with the lowest `Priority` there comes
/// first, then those without one, and of two alike the first by name.
fn theirs<'a>(inputs: &Inputs<'a>, order: &str) -> Vec<&'a [u8]> {
    let mut said: HashMap<String, (bool, u32)> = HashMap::new();
    let mut section = String::new();
    for line in order.lines().map(str::trim) {
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            section = name.trim().to_ascii_lowercase();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let own = said.entry(section.clone()).or_insert((true, u32::MAX));
        match (key.trim().to_ascii_lowercase().as_str(), value.trim()) {
            ("enabled", value) => own.0 = value != "0" && !value.eq_ignore_ascii_case("false"),
            ("priority", value) => own.1 = value.parse().unwrap_or(u32::MAX),
            _ => {}
        }
    }
    let theirs = inputs.iter().filter_map(|(name, bytes)| {
        let name = name.to_ascii_lowercase();
        let folder = name
            .strip_prefix("game:mods/")?
            .split('/')
            .next()?
            .to_owned();
        let (is_on, priority) = said.get(&folder).copied().unwrap_or((true, u32::MAX));
        is_on.then_some((priority, folder, *bytes))
    });
    let mut theirs: Vec<_> = theirs.collect();
    theirs.sort_by(|a, b| (b.0, &b.1).cmp(&(a.0, &a.1)));
    theirs.into_iter().map(|(.., bytes)| bytes).collect()
}

/// The archive of what `effects` merge, each file by its record.
fn archive(
    effects: &[Effect],
    inputs: &Inputs<'_>,
    left: &mut dyn FnMut(String),
) -> Result<Vec<u8>, String> {
    let own = inputs
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(XML));
    let (_, own) = own.ok_or("the game's own XML is missing")?;
    let version = bundle::header(own)?.version;
    let games = bundle::entries_of(own)?;
    // By the file, what each mod has of it, and whether the last one's is taken whole.
    let mut files: BTreeMap<String, (String, Vec<Vec<u8>>, bool)> = BTreeMap::new();
    for effect in effects {
        let member = effect.members.first().ok_or("a merge names no file")?;
        let part = |offset: u64| {
            let name = format!("{}:{member}@{offset}", effect.src);
            let part = inputs.iter().find(|(own, _)| *own == name);
            part.map(|(_, bytes)| *bytes)
                .ok_or(format!("{name} is missing"))
        };
        let start = part(0)?;
        let header = bundle::header(start)?;
        let table = start.get(bundle::HEADER as usize..).unwrap_or_default();
        let entries = bundle::table(&header, table)?;
        for record in &effect.records {
            let entry = find(&entries, record).ok_or(format!("{member} has no {record}"))?;
            let bytes = bundle::unpack(entry, part(entry.offset)?)?;
            let own = files.entry(record.to_ascii_lowercase());
            let is_whole = effect.parts.iter().any(Part::is_whole);
            own.or_insert_with(|| (record.clone(), Vec::new(), is_whole))
                .1
                .push(bytes);
        }
    }
    let made: Result<Vec<_>, String> = files
        .into_values()
        .map(|(record, mut mods, is_whole)| {
            if is_whole {
                return Ok((record, mods.pop().unwrap_or_default()));
            }
            let entry = find(&games, &record).ok_or(format!("the game has no {record}"))?;
            let packed = entry.offset as usize..entry.offset as usize + entry.packed as usize;
            let base = bundle::unpack(entry, own.get(packed).unwrap_or_default())?;
            let mods: Vec<&[u8]> = mods.iter().map(Vec::as_slice).collect();
            let made = merged(&base, &mods, kind(&record), left);
            Ok((record, made))
        })
        .collect();
    bundle::write(version, &made?)
}

/// The file `record` of `entries`, its path with `/` between folders.
fn find<'e>(entries: &'e [Entry], record: &str) -> Option<&'e Entry> {
    let same = |entry: &&Entry| {
        entry.path.len() == record.len()
            && entry
                .path
                .bytes()
                .zip(record.bytes())
                .all(|(a, b)| a.eq_ignore_ascii_case(&b) || a == b'\\' && b == b'/')
    };
    entries.iter().find(same)
}

#[cfg(test)]
mod tests {
    use super::{Effect, make, theirs};
    use crate::bundle::{self, Version, write};
    use crate::tell::{Part, XML};

    /// An expansion's XML has no base at hand: of two mods' copies the last is taken.
    #[test]
    fn a_text_with_no_base_is_the_last_mod_s() {
        let path = "dlc/bob/data/swords.xml";
        let archive = |text: &str| write(Version::V3, &[(path.to_owned(), text.into())]).unwrap();
        let game = write(
            Version::V3,
            &[("items/a.xml".to_owned(), b"<a/>\n".to_vec())],
        )
        .unwrap();
        let mods = [
            ("A", archive("<a>\n<one/>\n</a>\n")),
            ("B", archive("<a>\n<two/>\n</a>\n")),
        ];
        let mut inputs = vec![(XML.to_owned(), &game[..])];
        let mut effects = Vec::new();
        for (name, bytes) in &mods {
            let entry = bundle::entries_of(bytes).unwrap().remove(0);
            let table = bundle::HEADER + u64::from(bundle::header(bytes).unwrap().table);
            let (from, packed) = (entry.offset, u64::from(entry.packed));
            for (at, length) in [(0, table), (from, packed)] {
                let part = &bytes[at as usize..(at + length) as usize];
                inputs.push((format!("{name}:blob0.bundle@{at}"), part));
            }
            let part = |offset, length| Part {
                member: "blob0.bundle".to_owned(),
                offset,
                length,
            };
            effects.push(Effect {
                src: (*name).to_owned(),
                target: "game:mods/mod00000_umodm/content/blob0.bundle".to_owned(),
                records: vec![path.to_owned()],
                members: vec!["blob0.bundle".to_owned()],
                parts: vec![part(0, table), part(from, packed), part(0, 0)],
            });
        }
        let inputs: Vec<(&str, &[u8])> = { inputs.iter() }
            .map(|(name, bytes)| (name.as_str(), *bytes))
            .collect();
        let made = make(&effects, None, &inputs, &mut |left| panic!("{left}")).unwrap();
        let entry = bundle::entries_of(&made).unwrap().remove(0);
        let packed = &made[entry.offset as usize..][..entry.packed as usize];
        assert_eq!(
            bundle::unpack(&entry, packed).unwrap(),
            b"<a>\n<two/>\n</a>\n"
        );
    }

    #[test]
    fn the_player_s_own_mods_come_in_his_order() {
        let names = ["modB", "modA", "modLate", "modOff", "modFirst"];
        let files = names.map(|name| format!("game:mods/{name}/content/scripts/a.ws"));
        let inputs: Vec<(&str, &[u8])> = { files.iter().zip(names) }
            .map(|(file, name)| (file.as_str(), name.as_bytes()))
            .chain([("game:content/content0/scripts/a.ws", &b"the game"[..])])
            .collect();
        let order = "[modLate]\r\nEnabled=1\r\nPriority=9\r\n\r\n[MODFIRST]\nPriority = 1\n\
                     [modOff]\nEnabled=0\nPriority=0\n";
        // The game reads the last of these before any other.
        let own = theirs(&inputs, order);
        assert_eq!(own, [&b"modB"[..], b"modA", b"modLate", b"modFirst"]);
    }
}
