//! What a mod changes of the game's own files, against those the player has: its
//! scripts, the XML in its archives, the options it adds to the game's menus, and the
//! lines it asks to put in his settings (SPEC §7 *Merged records*).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::bundle::{self, Entry};
use crate::merge::{self, Change, Kind};
use crate::mod_file::{File, file, kind};
use crate::settings;
use crate::text::decode;

/// The folder of merged files. The game reads a file from the mod whose name comes
/// first, when nothing else says which: this one comes before all.
pub const MERGED: &str = "game:mods/mod00000_umodm/content";
/// The game's own scripts.
pub const SCRIPTS: &str = "game:content/content0/scripts";
/// The archive that has the game's own XML.
pub const XML: &str = "game:content/content0/bundles/xml.bundle";
/// The archive a patch of the classic game brought beside it, 475 MB of files that are
/// newer than those of the others.
const PATCH: &str = "game:content/patch1/bundles/patch.bundle";
/// The game's own menus.
const MENUS: &str = "game:bin/config/r4game/user_config_matrix/pc";
/// What the game's keys do on each keyboard.
const KEYS: [&str; 3] = ["qwerty", "azerty", "qwertz"];

/// A `[[mod]]` that says what its files are, and leaves where they go to umodm.
#[derive(Debug, Default, Serialize)]
pub struct Mod {
    #[serde(rename = "merge", skip_serializing_if = "Vec::is_empty")]
    pub merges: Vec<Merge>,
    #[serde(rename = "setting", skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<Setting>,
}

/// A `[[mod.merge]]`: one file of the game's a file of the mod's is a copy of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Merge {
    pub target: String,
    pub records: Vec<String>,
    pub members: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
    pub changes: Vec<Change>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub always: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

/// A part of a member. One of no length says that the last mod's file is taken whole:
/// the game's own is not to merge with ([`Part::is_whole`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub member: String,
    pub offset: u64,
    pub length: u64,
}

impl Part {
    pub fn is_whole(&self) -> bool {
        self.length == 0
    }
}

/// A `[[mod.setting]]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Setting {
    pub member: String,
    pub target: &'static str,
    pub op: &'static str,
    pub expr: String,
}

/// A range of a file: of the mod's by its path, of the game's by its game path.
pub type Range = (String, u64, u64);

/// What it takes to tell a mod.
pub enum Told {
    /// These ranges first.
    Need(Vec<Range>),
    Mod(Mod),
}

/// The ranges read so far, and those to read next.
struct Pieces<'a> {
    read: HashMap<(&'a str, u64), &'a [u8]>,
    need: RefCell<Vec<Range>>,
}

impl<'a> Pieces<'a> {
    /// The bytes of `path` from `offset`; none for now, when they were not read.
    fn get(&self, path: &str, offset: u64, length: u64) -> Option<&'a [u8]> {
        let known = self.read.get(&(path, offset)).copied();
        if known.is_none() {
            let range = (path.to_owned(), offset, length);
            let mut need = self.need.borrow_mut();
            if !need.contains(&range) {
                need.push(range);
            }
        }
        known
    }

    /// The whole of one of the game's files, empty where there is none.
    fn game(&self, path: &str) -> Option<&'a [u8]> {
        self.get(path, 0, u64::MAX)
    }

    /// The files of the archive at `path`, of `size` bytes if that is known, and how
    /// long what lists them is; none in one that cannot be read.
    fn table(&self, path: &str, size: Option<u64>) -> Option<Option<(Vec<Entry>, u64)>> {
        let ends = |end: u64| size.is_none_or(|size| end <= size);
        if !ends(bundle::HEADER) {
            return Some(None);
        }
        let Ok(header) = bundle::header(self.get(path, 0, bundle::HEADER)?) else {
            return Some(None);
        };
        let length = u64::from(header.table);
        if !ends(bundle::HEADER + length) {
            return Some(None);
        }
        let table = self.get(path, bundle::HEADER, length)?;
        let entries = bundle::table(&header, table).ok();
        Some(entries.map(|entries| (entries, bundle::HEADER + length)))
    }
}

/// What the mod whose files are `paths`, each with its size, says. `files` are those
/// that were read whole, and `pieces` the ranges read of the others.
pub fn tell(
    paths: &[(&str, u64)],
    files: &HashMap<&str, &[u8]>,
    pieces: HashMap<(&str, u64), &[u8]>,
) -> Option<Told> {
    let pieces = Pieces {
        read: pieces,
        need: RefCell::default(),
    };
    let known: Vec<(&str, u64, File<'_>)> = { paths.iter() }
        .filter_map(|&(path, size)| Some((path, size, file(path)?)))
        .collect();
    // All is asked for before any is compared: each round starts again.
    let mut told = Vec::new();
    for &(path, _, file) in &known {
        let bytes = files.get(path).copied();
        match file {
            File::Script { rel, .. } => {
                let base = pieces.game(&format!("{SCRIPTS}/{rel}"));
                told.push((path, file, bytes.unwrap_or_default(), base));
            }
            File::Menu(name) => {
                let base = pieces.game(&format!("{MENUS}/{}", name.to_ascii_lowercase()));
                told.push((path, file, bytes.unwrap_or_default(), base));
            }
            File::Settings(_) => told.push((path, file, bytes.unwrap_or_default(), Some(&[]))),
            File::Bundle => {}
        }
    }
    let texts = bundled(&known, &pieces);
    let is_whole = |file: &File<'_>| matches!(file, File::Settings(name) if name.eq_ignore_ascii_case("input.settings"));
    let own = match known.iter().any(|(.., file)| is_whole(file)) {
        true => KEYS.map(|layout| {
            let path = format!("game:bin/config/r4game/legacy/base/input_{layout}.ini");
            pieces.game(&path)
        }),
        false => [None; 3],
    };
    let need = pieces.need.take();
    if !need.is_empty() {
        return Some(Told::Need(need));
    }

    let own: Vec<String> = own
        .into_iter()
        .flatten()
        .map(|bytes| decode(bytes).0)
        .collect();
    let mut out = Mod::default();
    for (path, file, bytes, base) in told {
        let text = decode(bytes).0;
        let base = base.unwrap_or_default();
        match file {
            File::Script { rel, over } => {
                let (changes, is_older) = changes(base, &text, Kind::Script, rel);
                // umodm never writes over the game's own: what is meant to go there is
                // merged, and what is the same as there is nothing.
                if over && changes.is_empty() {
                    continue;
                }
                let always = over || is_older;
                out.merges.push(Merge {
                    target: format!("{MERGED}/scripts/{rel}"),
                    records: Vec::new(),
                    members: vec![path.to_owned()],
                    parts: Vec::new(),
                    changes,
                    always,
                    optional: false,
                });
            }
            File::Menu(name) if !base.is_empty() => {
                let (changes, _) = changes(base, &text, Kind::Menu, name);
                if !changes.is_empty() {
                    out.merges.push(Merge {
                        target: format!("{MENUS}/{name}"),
                        records: Vec::new(),
                        members: vec![path.to_owned()],
                        parts: Vec::new(),
                        changes,
                        always: false,
                        optional: true,
                    });
                }
            }
            File::Settings(name) => {
                let said = settings::said(name, &text, &own);
                let mut set = |target, op, lines: &[String]| {
                    if !lines.is_empty() {
                        out.settings.push(Setting {
                            member: path.to_owned(),
                            target,
                            op,
                            expr: lines.join("\n"),
                        });
                    }
                };
                set(settings::KEYS, "ini_add", &said.keys);
                for target in settings::OPTIONS {
                    set(target, "ini_missing", &said.options);
                }
            }
            File::Menu(_) | File::Bundle => {}
        }
    }
    for text in texts {
        out.merges.extend(text.merges());
    }
    let is_none = out.merges.is_empty() && out.settings.is_empty();
    (!is_none).then_some(Told::Mod(out))
}

/// What `text` changes of the game's `base`, and whether it is of an older game.
fn changes(base: &[u8], text: &str, kind: Kind, name: &str) -> (Vec<Change>, bool) {
    if base.is_empty() {
        return (merge::told_whole(text, kind, name), false);
    }
    let told = merge::told(&decode(base).0, text, kind, name);
    (told.changes, told.is_older)
}

/// A text of an archive of the mod's.
struct Text<'a> {
    member: &'a str,
    /// Its path in the archive, with `/` between folders.
    path: String,
    /// How long what lists the archive's files is.
    table: u64,
    entry: Entry,
    bytes: Vec<u8>,
    /// The game's own; none where that is not at hand.
    base: Option<Vec<u8>>,
}

impl Text<'_> {
    /// Its merge into the archive of merged files, and into the list the game finds
    /// its files with: that one is made with the archive, and says nothing.
    fn merges(self) -> [Merge; 2] {
        let name = self.path.rsplit('/').next().unwrap_or(&self.path);
        let (kind, text) = (kind(&self.path), decode(&self.bytes).0);
        let changes = match &self.base {
            Some(base) => merge::told(&decode(base).0, &text, kind, name).changes,
            None => merge::told_whole(&text, kind, name),
        };
        let all: Vec<&str> = changes.iter().map(|change| change.makes.as_str()).collect();
        let listed = Change {
            name: String::new(),
            from: 0,
            to: 0,
            makes: format!("{:x}", merge::hash(all.into_iter())),
            adds: Vec::new(),
            group: None,
        };
        let part = |offset, length| Part {
            member: self.member.to_owned(),
            offset,
            length,
        };
        let row = part(self.entry.offset, u64::from(self.entry.packed));
        let mut rows = vec![part(0, self.table), row];
        rows.extend(self.base.is_none().then(|| part(0, 0)));
        let merge = |file: &str, parts, changes| Merge {
            target: format!("{MERGED}/{file}"),
            records: vec![self.path.clone()],
            members: vec![self.member.to_owned()],
            parts,
            changes,
            always: false,
            optional: false,
        };
        [
            merge("blob0.bundle", rows, changes),
            merge(
                "metadata.store",
                vec![part(0, bundle::HEADER)],
                vec![listed],
            ),
        ]
    }
}

/// The texts of the archives among `known`, once all it takes was read.
fn bundled<'a>(known: &[(&'a str, u64, File<'_>)], pieces: &Pieces<'_>) -> Vec<Text<'a>> {
    let bundles = known.iter().filter(|(.., file)| *file == File::Bundle);
    let mut found: Vec<(&str, u64, u64, Entry)> = Vec::new();
    for &(path, size, _) in bundles {
        let Some(Some((entries, table))) = pieces.table(path, Some(size)) else {
            continue;
        };
        let is_text = |entry: &Entry| {
            let ending = entry.path.rsplit_once('.').map_or("", |(_, ending)| ending);
            ["xml", "csv"]
                .iter()
                .any(|text| text.eq_ignore_ascii_case(ending))
        };
        let ends = |entry: &Entry| entry.offset + u64::from(entry.packed) <= size;
        let texts = entries
            .into_iter()
            .filter(|entry| is_text(entry) && ends(entry));
        found.extend(texts.map(|entry| (path, size, table, entry)));
    }
    if found.is_empty() {
        return Vec::new();
    }
    let (own, patch) = (pieces.table(XML, None), pieces.table(PATCH, None));
    let (Some(Some((own, _))), Some(patch)) = (own, patch) else {
        return Vec::new();
    };
    // One the game has a newer one of in its patch has no base at hand, nor has one of
    // an expansion's, which are in an archive of 1 GB: of two mods that change it, the
    // last one's is taken, and the plan says so.
    let patch = patch.into_iter().flat_map(|(entries, _)| entries);
    let patched: HashSet<String> = patch.map(|entry| entry.path.to_ascii_lowercase()).collect();
    let own: HashMap<String, Entry> = { own.into_iter() }
        .map(|entry| (entry.path.to_ascii_lowercase(), entry))
        .filter(|(path, _)| !patched.contains(path))
        .collect();
    let mut texts = Vec::new();
    for (member, _, table, entry) in found {
        let game = own.get(&entry.path.to_ascii_lowercase());
        let read = |path: &str, entry: &Entry| {
            let packed = pieces.get(path, entry.offset, u64::from(entry.packed))?;
            Some(bundle::unpack(entry, packed))
        };
        let base = match game {
            Some(game) => read(XML, game).map(|base| base.map(Some)),
            None => Some(Ok(None)),
        };
        if let (Some(Ok(bytes)), Some(Ok(base))) = (read(member, &entry), base) {
            texts.push(Text {
                member,
                path: entry.path.replace('\\', "/"),
                table,
                entry,
                bytes,
                base,
            });
        }
    }
    texts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bundle::{Version, write};

    const SWORDS: &str = "items/swords.xml";

    fn bundle(files: &[(&str, &str)]) -> Vec<u8> {
        let files: Vec<(String, Vec<u8>)> = { files.iter() }
            .map(|(path, text)| ((*path).to_owned(), text.as_bytes().to_vec()))
            .collect();
        write(Version::V3, &files).unwrap()
    }

    /// What is told of a mod of `files` beside the game's `own`, whose ranges are read
    /// as they are asked for.
    fn told(files: &[(&str, &[u8])], own: &[(&str, &[u8])]) -> Option<Mod> {
        let paths: Vec<(&str, u64)> = { files.iter() }
            .map(|(path, bytes)| (*path, bytes.len() as u64))
            .collect();
        let whole = files.iter().filter(|(path, _)| !path.ends_with(".bundle"));
        let whole: HashMap<&str, &[u8]> = whole.copied().collect();
        let mut read: Vec<(Range, Vec<u8>)> = Vec::new();
        for _ in 0..8 {
            let pieces = read
                .iter()
                .map(|((path, offset, _), bytes)| ((path.as_str(), *offset), &bytes[..]));
            match tell(&paths, &whole, pieces.collect())? {
                Told::Mod(told) => return Some(told),
                Told::Need(ranges) => {
                    for (path, offset, length) in ranges {
                        let mut all = files.iter().chain(own);
                        let file = all
                            .find(|(name, _)| *name == path)
                            .map_or(&[][..], |(_, bytes)| bytes);
                        let start = file.len().min(offset as usize);
                        let end = file
                            .len()
                            .min(start.saturating_add(length.min(1 << 40) as usize));
                        read.push(((path, offset, length), file[start..end].to_vec()));
                    }
                }
            }
        }
        panic!("it never stops asking");
    }

    #[test]
    fn a_text_of_an_archive_is_told_against_the_game_s() {
        let mine = bundle(&[
            (SWORDS, "<a>\n<b/>\n</a>\n"),
            ("own.xml", "<c/>\n"),
            ("a.dds", "x"),
        ]);
        let game = bundle(&[(SWORDS, "<a>\n</a>\n"), ("other.xml", "<d/>\n")]);
        let of = |own: &[(&str, &[u8])]| told(&[("modA/content/blob0.bundle", &mine)], own);
        let merges = of(&[(XML, &game)]).unwrap().merges;
        let names: Vec<&str> = { merges.iter() }
            .map(|merge| merge.target.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(names, ["blob0.bundle", "metadata.store"].repeat(2));
        // The first has a base, and the second is the mod's own.
        let whole = |merges: &[Merge]| -> Vec<(String, bool)> {
            let archives = merges.iter().step_by(2);
            let is_whole = |it: &Merge| it.parts.iter().any(Part::is_whole);
            archives
                .map(|it| (it.records[0].clone(), is_whole(it)))
                .collect()
        };
        let own = ("own.xml".to_owned(), true);
        assert_eq!(whole(&merges), [(SWORDS.to_owned(), false), own.clone()]);
        // The classic game may have a newer one in its patch: the older is no base.
        let patch = bundle(&[(SWORDS, "<a>\n<new/>\n</a>\n")]);
        let merges = of(&[(XML, &game), (PATCH, &patch)]).unwrap().merges;
        assert_eq!(whole(&merges), [(SWORDS.to_owned(), true), own]);
        // Without the game's, or with one that cannot be read, nothing is told.
        assert!(of(&[]).is_none());
        assert!(of(&[(XML, &game[..40])]).is_none());
        // So is one of an expansion's, and one that is cut short.
        assert!(told(&[("dlcA/content/blob0.bundle", &mine)], &[(XML, &game)]).is_none());
        assert!(
            told(
                &[("modA/content/blob0.bundle", &mine[..20])],
                &[(XML, &game)]
            )
            .is_none()
        );
    }

    #[test]
    fn a_script_put_over_the_game_s_is_always_merged() {
        let game: (&str, &[u8]) = (
            "game:content/content0/scripts/game/a.ws",
            b"function a() {}\n",
        );
        let over = "content/content0/scripts/game/a.ws";
        assert!(told(&[(over, game.1)], &[game]).is_none());
        let merges = told(&[(over, b"function b() {}\n")], &[game])
            .unwrap()
            .merges;
        assert!(merges[0].always);
        let own = told(&[("modA/content/scripts/game/a.ws", game.1)], &[game])
            .unwrap()
            .merges;
        // The same as the game's, it still hides what a mod before it changes.
        assert!(own[0].changes.is_empty() && !own[0].always);
    }
}
