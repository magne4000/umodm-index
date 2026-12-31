//! The games' settings files, and what a config delta (`.m3cd`) changes in
//! them: the first game's `Coalesced_INT.bin`, a DLC's `.ini` files in the
//! second, and its `Default_<DLC>.bin` in the third.

use std::collections::{BTreeMap, BinaryHeap, HashMap};

use super::package::{Reader, put};

/// How a value counts, as the third game writes it and as an `.ini` marks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// `>`: in place of every other.
    New = 0,
    /// `!`: the whole property goes.
    Clear = 1,
    /// `.`, or no mark.
    Add = 2,
    /// `+`: unless it is there.
    Unique = 3,
    /// `-`: that value goes.
    Remove = 4,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Value {
    pub action: Action,
    pub text: String,
}

/// Things kept in order, found by a name whose case does not count.
#[derive(Clone, Debug)]
pub struct Table<T> {
    list: Vec<(String, T)>,
    index: HashMap<String, usize>,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            index: HashMap::new(),
        }
    }
}

impl<T: Default> Table<T> {
    pub fn iter(&self) -> impl Iterator<Item = (&str, &T)> {
        self.list.iter().map(|(name, item)| (name.as_str(), item))
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn get(&self, name: &str) -> Option<&T> {
        self.index
            .get(&name.to_lowercase())
            .map(|&at| &self.list[at].1)
    }

    fn get_mut(&mut self, name: &str) -> Option<&mut T> {
        self.index
            .get(&name.to_lowercase())
            .map(|&at| &mut self.list[at].1)
    }

    /// The one of that name, added at the end when there is none.
    pub fn entry(&mut self, name: &str) -> &mut T {
        let at = *self
            .index
            .entry(name.to_lowercase())
            .or_insert(self.list.len());
        if at == self.list.len() {
            self.list.push((name.to_owned(), T::default()));
        }
        &mut self.list[at].1
    }

    /// Drops the one of exactly that name.
    fn remove(&mut self, name: &str) {
        self.list.retain(|(known, _)| known != name);
        let names = self.list.iter().enumerate();
        self.index = names
            .map(|(at, (name, _))| (name.to_lowercase(), at))
            .collect();
    }
}

pub type Section = Table<Vec<Value>>;

/// One settings file: `BIOEngine`, say.
#[derive(Clone, Debug, Default)]
pub struct Asset {
    /// The path a compiled file knows it by.
    pub path: String,
    pub sections: Table<Section>,
}

/// Every settings file of a game or a DLC, by its name without extension.
pub type Config = Table<Asset>;

/// A text file's text.
pub fn text(bytes: &[u8]) -> String {
    let wide = |bytes: &[u8], read: fn([u8; 2]) -> u16| {
        let units = bytes.as_chunks().0.iter().map(|&pair| read(pair));
        char::decode_utf16(units)
            .map(|c| c.unwrap_or('\u{FFFD}'))
            .collect()
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        bytes => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// The mark a property's name starts with, and the rest.
fn mark(name: &str) -> (Option<Action>, &str) {
    let action = match name.as_bytes().first() {
        Some(b'+') => Action::Unique,
        Some(b'!') => Action::Clear,
        Some(b'-') => Action::Remove,
        Some(b'.') => Action::Add,
        Some(b'>') => Action::New,
        _ => return (None, name),
    };
    (Some(action), &name[1..])
}

fn stem(name: &str) -> &str {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

fn read_line(section: &mut Section, name: &str, value: &str) {
    let (action, name) = mark(name);
    let action = action.unwrap_or(Action::Add);
    section.entry(name).push(Value {
        action,
        text: value.to_owned(),
    });
}

/// Reads an `.ini`, or a config delta.
pub fn read_ini(text: &str) -> Table<Section> {
    let mut sections = Table::default();
    let mut current: Option<String> = None;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let name = line.trim_matches(['[', ']']);
            sections.entry(name);
            current = Some(name.to_owned());
        } else if let (Some(section), Some((name, value))) = (&current, line.split_once('='))
            && !name.is_empty()
        {
            read_line(sections.entry(section), name.trim(), value.trim());
        }
    }
    sections
}

/// An `.ini`'s text, with the marks the second game knows.
pub fn write_ini(sections: &Table<Section>) -> String {
    let mut out = String::new();
    for (i, (name, section)) in sections.iter().enumerate() {
        if i > 0 {
            out.push_str("\r\n");
        }
        out.push_str(&format!("[{name}]\r\n"));
        for (name, values) in section.iter() {
            for value in values {
                out.push_str(&format!(
                    "{}{name}={}\r\n",
                    prefix(value.action),
                    value.text
                ));
            }
        }
    }
    out
}

fn prefix(action: Action) -> &'static str {
    match action {
        Action::Unique => "+",
        Action::Clear => "!",
        Action::Remove => "-",
        Action::Add | Action::New => "",
    }
}

/// The settings files Mod Manager knows.
const KNOWN: [&str; 18] = [
    "BioAI",
    "BioCompat",
    "BioCredits",
    "BioDifficulty",
    "BioEditor",
    "BioEditorKeyBindings",
    "BIoEditorUserSettings",
    "BioEngine",
    "BioGame",
    "BioGuiResources",
    "BioInput",
    "BioLightmass",
    "BioParty",
    "BioStringTypeMap",
    "BioTest",
    "BioUI",
    "BioQA",
    "BioWeapon",
];

pub fn is_known(name: &str) -> bool {
    KNOWN.iter().any(|known| known.eq_ignore_ascii_case(name))
}

/// Each settings file a delta changes, with the section and what it adds:
/// its sections are named `BioUI.ini SFXGame.Section`.
pub fn read_delta(text: &str) -> Result<Vec<(String, String, Section)>, String> {
    let sections = read_ini(text);
    let parts = sections.iter().map(|(name, section)| {
        let (file, name) = name
            .split_once(' ')
            .ok_or_else(|| format!("its section [{name}] does not name a settings file"))?;
        Ok((stem(file).to_owned(), name.to_owned(), section.clone()))
    });
    parts.collect()
}

/// Applies one property of a delta. `first`: to the first game, whose file
/// keeps no marks.
fn merge(section: &mut Section, name: &str, incoming: &[Value], first: bool) {
    // `+-Name=…` adds a line that takes away.
    if let (Some(action), name) = mark(name) {
        let all: Vec<Value> = incoming
            .iter()
            .map(|value| Value {
                action,
                text: value.text.clone(),
            })
            .collect();
        let known = section.get(name).is_some_and(|values| {
            values.iter().any(|value| {
                value.action == all[0].action
                    && value.text.to_lowercase() == all[0].text.to_lowercase()
            })
        });
        match incoming[0].action {
            Action::Add => section.entry(name).extend(all),
            Action::Unique if !known => section.entry(name).extend(all),
            _ => {}
        }
        return;
    }
    let plain = |action| if first { Action::Add } else { action };
    for value in incoming {
        let of = |action| Value {
            action,
            text: value.text.clone(),
        };
        match value.action {
            Action::New => *section.entry(name) = vec![of(plain(Action::New))],
            Action::Add => section.entry(name).push(of(Action::Add)),
            // Mod Manager adds it again when it is there.
            Action::Unique => section.entry(name).push(of(plain(Action::Unique))),
            Action::Clear => section.remove(name),
            Action::Remove => {
                let mut add = !first;
                if let Some(values) = section.get_mut(name) {
                    let mut at = values.len();
                    while at > 0 {
                        at -= 1;
                        if values[at].text != value.text {
                            continue;
                        }
                        if values.remove(at).action == Action::Remove {
                            add = false;
                            break;
                        }
                    }
                }
                if add {
                    section.entry(name).push(of(Action::Remove));
                }
            }
        }
    }
}

/// Applies a delta. `only`: to that settings file, the others being another
/// file's.
pub fn apply(
    config: &mut Config,
    delta: &str,
    first: bool,
    only: Option<&str>,
) -> Result<(), String> {
    for (file, name, section) in read_delta(delta)? {
        if only.is_some_and(|only| !only.eq_ignore_ascii_case(&file)) {
            continue;
        }
        if config.get(&file).is_none() {
            if !is_known(&file) {
                return Err(format!("the settings file {file} does not exist"));
            }
            let path = if first {
                format!("..\\..\\BIOGame\\Config\\{file}.ini")
            } else {
                format!("..\\..\\biogame\\config\\{}.ini", file.to_lowercase())
            };
            config.entry(&file).path = path;
        }
        let into = config.entry(&file).sections.entry(&name);
        for (name, values) in section.iter() {
            merge(into, name, values, first);
        }
    }
    Ok(())
}

/// Drops the values of the third game's settings that later ones undo, as
/// Mod Manager does each time it reads them.
pub fn settle(config: &mut Config) {
    for (_, asset) in &mut config.list {
        for (_, values) in asset
            .sections
            .list
            .iter_mut()
            .flat_map(|(_, section)| &mut section.list)
        {
            let mut kept: Vec<Value> = Vec::with_capacity(values.len());
            for value in values.drain(..) {
                let same = |known: &Value| known.text.to_lowercase() == value.text.to_lowercase();
                match value.action {
                    Action::New | Action::Clear => kept.clear(),
                    Action::Add => {}
                    Action::Unique => {
                        if kept
                            .iter()
                            .any(|known| known.action != Action::Remove && same(known))
                        {
                            continue;
                        }
                    }
                    Action::Remove => kept.retain(|known| !same(known)),
                }
                kept.push(value);
            }
            *values = kept;
        }
    }
}

/// Reads the first game's compiled settings.
pub fn read_bundle(bytes: &[u8]) -> Result<Config, String> {
    let mut r = Reader::new(bytes, 0);
    let mut config = Config::default();
    for _ in 0..r.count()? {
        let path = r.string()?;
        let asset = config.entry(stem(&path));
        asset.path = path;
        for _ in 0..r.count()? {
            let name = r.string()?;
            let count = r.count()?;
            if count == 0 {
                continue;
            }
            let section = asset.sections.entry(&name);
            for _ in 0..count {
                let (name, value) = (r.string()?, r.string()?);
                // The game keeps no `.` nor `>`: here they are a name's own.
                let (action, name) = match mark(&name) {
                    (Some(action), rest) if !name.starts_with(['.', '>']) => (action, rest),
                    _ => (Action::Add, &*name),
                };
                section.entry(name).push(Value {
                    action,
                    text: value.trim().to_owned(),
                });
            }
        }
    }
    Ok(config)
}

pub fn write_bundle(config: &Config) -> Vec<u8> {
    let mut out = Vec::new();
    let string = |out: &mut Vec<u8>, text: &str| {
        if text.is_empty() {
            return put(out, 0);
        }
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        put(out, -(units.len() as i32));
        units.iter().for_each(|unit| out.extend(unit.to_le_bytes()));
    };
    put(&mut out, config.len() as i32);
    for (_, asset) in config.iter() {
        string(&mut out, &asset.path);
        put(&mut out, asset.sections.len() as i32);
        for (name, section) in asset.sections.iter() {
            string(&mut out, name);
            put(
                &mut out,
                section.iter().map(|(_, values)| values.len() as i32).sum(),
            );
            for (name, values) in section.iter() {
                for value in values {
                    string(&mut out, &format!("{}{name}", prefix(value.action)));
                    string(&mut out, &value.text);
                }
            }
        }
    }
    out
}

const COMPILED: u32 = 0x666D_726D;

/// The checksum the third game finds a name by.
fn hash(text: &str) -> u32 {
    let step = |sum: u32, unit: u16| {
        let mut part = (sum >> 24 ^ u32::from(unit)) << 24;
        for _ in 0..8 {
            part = part << 1 ^ if part >> 31 == 1 { 0x04C1_1DB7 } else { 0 };
        }
        part ^ sum << 8
    };
    !text.encode_utf16().fold(!0, step)
}

/// Reads the settings of the third game or of one of its DLC.
pub fn read_compiled(bytes: &[u8]) -> Result<Config, String> {
    let mut r = Reader::new(bytes, 0);
    if r.i32()? as u32 != COMPILED || r.i32()? != 1 {
        return Err("it is not a settings file of Mass Effect 3".into());
    }
    r.take(8)?;
    let [strings, tree, index] = [r.count()?, r.count()?, r.count()?];
    r.take(4)?;
    let (strings, tree) = (r.take(strings)?, r.take(tree)?);
    let index = r.take(index)?;
    r.take(4)?;
    let data = &bytes[r.at..];

    let mut r = Reader::new(strings, 4);
    let mut names = Vec::new();
    for _ in 0..r.count()? {
        r.i32()?;
        let at = r.count()? + 8;
        let mut r = Reader::new(strings, at);
        let length = usize::from(r.u16()?);
        names.push(String::from_utf8_lossy(r.take(length)?).into_owned());
    }
    let mut r = Reader::new(tree, 0);
    let count = r.u16()?;
    let nodes = (0..count).map(|_| Ok([r.i32()?, r.i32()?]));
    let nodes = nodes.collect::<Result<Vec<_>, String>>()?;
    let decode = |bit: usize| -> Result<String, String> {
        let mut bits = (bit..).map(|bit| data.get(bit / 8).map(|byte| byte >> (bit % 8) & 1));
        let mut units = Vec::new();
        loop {
            let mut node = nodes.len() as i32 - 1;
            while node >= 0 {
                let bit = bits.next().flatten().ok_or("unexpected end of file")?;
                node = nodes.get(node as usize).ok_or("a value is damaged")?[usize::from(bit)];
            }
            match (-1 - node) as u16 {
                0 => break Ok(String::from_utf16_lossy(&units)),
                unit => units.push(unit),
            }
        }
    };
    // Each list names its parts, by their place from its start.
    let list = |at: usize| -> Result<Vec<(&str, usize)>, String> {
        let mut r = Reader::new(index, at);
        let count = r.u16()?;
        let parts = (0..count).map(|_| {
            let name = names
                .get(usize::from(r.u16()?))
                .ok_or("a name is missing")?;
            Ok((name.as_str(), at + r.count()?))
        });
        parts.collect()
    };
    let mut config = Config::default();
    for (path, at) in list(0)? {
        let asset = config.entry(stem(path));
        path.clone_into(&mut asset.path);
        for (name, at) in list(at)? {
            let section = asset.sections.entry(name);
            for (name, at) in list(at)? {
                let values = section.entry(name);
                let mut r = Reader::new(index, at);
                for _ in 0..r.u16()? {
                    let place = r.i32()? as u32;
                    let action = match place >> 29 {
                        0 => Action::New,
                        1 => Action::Clear,
                        2 => Action::Add,
                        3 => Action::Unique,
                        4 => Action::Remove,
                        other => return Err(format!("a value is of kind {other}")),
                    };
                    let text = match action {
                        Action::Clear => String::new(),
                        _ => decode((place & 0x1FFF_FFFF) as usize)?,
                    };
                    values.push(Value { action, text });
                }
            }
        }
    }
    Ok(config)
}

/// The two children of each node of a Huffman tree, a leaf being -1 less its
/// unit, the root last; and each unit's bits.
pub fn tree(units: &[u16]) -> (Vec<[i32; 2]>, HashMap<u16, Vec<bool>>) {
    use std::cmp::Reverse;
    let mut counts: BTreeMap<u16, u64> = BTreeMap::from([(0, 1)]);
    for &unit in units {
        *counts.entry(unit).or_default() += 1;
    }
    if counts.len() == 1 {
        // A tree has two leaves at least.
        counts.insert(1, 0);
    }
    let leaves = counts
        .iter()
        .map(|(&unit, &count)| Reverse((count, -1 - i32::from(unit))));
    let mut heap: BinaryHeap<_> = leaves.collect();
    let mut nodes = Vec::new();
    while let (Some(Reverse(a)), Some(Reverse(b))) = (heap.pop(), heap.pop()) {
        nodes.push([a.1, b.1]);
        if heap.is_empty() {
            break;
        }
        heap.push(Reverse((a.0 + b.0, nodes.len() as i32 - 1)));
    }
    let mut codes = HashMap::new();
    let mut open = vec![(nodes.len() as i32 - 1, Vec::new())];
    while let Some((node, code)) = open.pop() {
        if node < 0 {
            codes.insert((-1 - node) as u16, code);
            continue;
        }
        for (bit, child) in [false, true].into_iter().zip(nodes[node as usize]) {
            let mut code = code.clone();
            code.push(bit);
            open.push((child, code));
        }
    }
    (nodes, codes)
}

pub fn write_compiled(config: &Config) -> Vec<u8> {
    let lower = |name: &str| name.to_lowercase();
    let mut names = vec![String::new()];
    let mut units: Vec<u16> = Vec::new();
    let mut longest = 0;
    for (_, asset) in config.iter() {
        names.push(asset.path.clone());
        for (name, section) in asset.sections.iter() {
            names.push(lower(name));
            for (name, values) in section.iter() {
                names.push(lower(name));
                for value in values.iter().filter(|value| value.action != Action::Clear) {
                    let before = units.len();
                    units.extend(value.text.encode_utf16().chain([0]));
                    longest = longest.max(units.len() - before - 1);
                }
            }
        }
    }
    names.sort_by_cached_key(|name| (hash(name), name.clone()));
    names.dedup();
    let place: HashMap<&str, u16> = names
        .iter()
        .enumerate()
        .map(|(at, name)| (name.as_str(), at as u16))
        .collect();

    let mut strings = Vec::new();
    put(&mut strings, 0);
    put(&mut strings, names.len() as i32);
    let mut at = names.len() * 8;
    for name in &names {
        strings.extend(hash(name).to_le_bytes());
        put(&mut strings, at as i32);
        at += 2 + name.len();
    }
    for name in &names {
        strings.extend((name.len() as u16).to_le_bytes());
        strings.extend(name.as_bytes());
    }
    let size = strings.len() as i32;
    strings[..4].copy_from_slice(&size.to_le_bytes());

    let (nodes, codes) = tree(&units);
    let mut huffman = (nodes.len() as u16).to_le_bytes().to_vec();
    nodes
        .iter()
        .flatten()
        .for_each(|&child| put(&mut huffman, child));

    let mut data: Vec<u8> = Vec::new();
    let mut bits = 0_u32;
    let mut encode = |text: &str| {
        let start = bits;
        for unit in text.encode_utf16().chain([0]) {
            for &bit in &codes[&unit] {
                if bits.is_multiple_of(8) {
                    data.push(0);
                }
                *data.last_mut().expect("a byte was just added") |= u8::from(bit) << (bits % 8);
                bits += 1;
            }
        }
        start
    };
    // A list: its length, then each part's name and place; then the parts.
    let list = |mut parts: Vec<(u16, Vec<u8>)>| {
        parts.sort_by_key(|&(name, _)| name);
        let mut out = (parts.len() as u16).to_le_bytes().to_vec();
        let mut at = 2 + parts.len() * 6;
        for (name, part) in &parts {
            out.extend(name.to_le_bytes());
            put(&mut out, at as i32);
            at += part.len();
        }
        parts.iter().for_each(|(_, part)| out.extend(part));
        out
    };
    let mut files = Vec::new();
    for (_, asset) in config.iter() {
        let mut sections = Vec::new();
        for (name, section) in asset.sections.iter() {
            let mut properties = Vec::new();
            for (name, values) in section.iter() {
                let mut out = (values.len() as u16).to_le_bytes().to_vec();
                for value in values {
                    let start = match value.action {
                        Action::Clear => 0,
                        _ => encode(&value.text),
                    };
                    out.extend(((value.action as u32) << 29 | start).to_le_bytes());
                }
                properties.push((place[&*lower(name)], out));
            }
            sections.push((place[&*lower(name)], list(properties)));
        }
        files.push((place[&*asset.path], list(sections)));
    }
    let index = list(files);

    let mut out = Vec::new();
    let longest_name = names.iter().map(String::len).max().unwrap_or(0);
    out.extend(COMPILED.to_le_bytes());
    let sizes = [strings.len(), huffman.len(), index.len(), data.len()];
    for part in [1, longest_name, longest].into_iter().chain(sizes) {
        put(&mut out, part as i32);
    }
    for part in [&strings, &huffman, &index] {
        out.extend(part);
    }
    out.extend(bits.to_le_bytes());
    out.extend(data);
    out
}
