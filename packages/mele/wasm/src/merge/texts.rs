//! The text tables in Mass Effect 1's packages (`BioTlkFile` objects), and what Mod
//! Manager's "Game 1 TLK merge" puts in them: an XML of texts for each table, as loose
//! files or packed together in one (`.m3za`).
//! https://github.com/ME3Tweaks/ME3TweaksModManager/blob/staticfiles/documentation/game1_tlk_merge.md
//! https://github.com/ME3Tweaks/LegendaryExplorer/tree/Beta/LegendaryExplorer/LegendaryExplorerCore/TLK/ME1

use std::collections::{HashMap, VecDeque};

use super::config;
use super::m3m::unpack;
use super::object::Object;
use super::package::{Package, Reader, put};
use super::props::Value;

/// The package and the table in it that a file of texts is for, by the file's name:
/// `<package>.<path of the table>.xml`.
pub fn place(name: &str) -> Option<(&str, &str)> {
    let (place, end) = name.rsplit_once('.')?;
    let (package, table) = place.split_once('.')?;
    let named = end.eq_ignore_ascii_case("xml") && !package.is_empty() && !table.is_empty();
    named.then_some((package, table))
}

/// One file of texts in a packed one.
#[derive(Debug, PartialEq)]
pub struct Packed {
    pub name: String,
    /// The option that turns it on; none for one that always applies.
    pub key: Option<String>,
    /// Where its bytes lie in the packed file, and how many they are.
    pub offset: u64,
    pub length: u64,
    /// How many they are once unpacked.
    size: usize,
}

impl Packed {
    pub fn unpack(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        unpack(bytes, self.size).map_err(|error| format!("{}: {error}", self.name))
    }
}

/// What lies before a packed file's list: a mark, the version and two lengths.
const START: usize = 13;

/// How much of a packed file its list ends in, by its first bytes; none when they are
/// too few to tell. One that is no packed file needs no more.
pub fn list_end(bytes: &[u8]) -> Option<u64> {
    let start = bytes.get(..START)?;
    let length = u32::from_le_bytes([start[9], start[10], start[11], start[12]]);
    let length = if start.starts_with(b"CTMD") {
        length
    } else {
        0
    };
    Some(START as u64 + u64::from(length))
}

/// The list of a packed file, by its first bytes.
pub fn list(bytes: &[u8]) -> Result<Vec<Packed>, String> {
    let mut r = Reader::new(bytes, 0);
    if r.take(4)? != b"CTMD" {
        return Err("it is no file of texts".into());
    }
    let version = r.u8()?;
    if !(1..=2).contains(&version) {
        return Err(format!("its version is not supported ({version})"));
    }
    let (size, length) = (r.count()?, r.count()?);
    let list = unpack(r.take(length)?, size)?;
    // The length of all the texts comes before them.
    let texts = r.at as u64 + 4;
    let mut r = Reader::new(&list, 0);
    let mut all = Vec::new();
    for _ in 0..r.count()? {
        let name = wide(&mut r)?;
        let (at, size, length) = (r.count()?, r.count()?, r.count()?);
        let key = if version == 1 { NO_KEY } else { r.u8()? };
        let packed = Packed {
            name,
            key: None,
            offset: texts + at as u64,
            length: length as u64,
            size,
        };
        all.push((packed, key));
    }
    let keys = if version == 1 { 0 } else { r.u8()? };
    let keys = (0..keys)
        .map(|_| wide(&mut r))
        .collect::<Result<Vec<_>, _>>()?;
    let keyed = all.into_iter().map(|(mut packed, key)| {
        if key != NO_KEY {
            let known = keys.get(usize::from(key));
            packed.key = Some(known.ok_or("it names an unknown option")?.clone());
        }
        Ok(packed)
    });
    keyed.collect()
}

/// The key of a file that no option turns on.
const NO_KEY: u8 = 0xFF;

/// UTF-16 up to a zero.
fn wide(r: &mut Reader<'_>) -> Result<String, String> {
    let mut units = Vec::new();
    loop {
        match r.u16()? {
            0 => return Ok(String::from_utf16_lossy(&units)),
            unit => units.push(unit),
        }
    }
}

/// The texts of an XML, each with its number.
fn read_xml(bytes: &[u8]) -> Result<Vec<(i32, Vec<u16>)>, String> {
    let text = config::text(bytes);
    let xml = roxmltree::Document::parse(&text).map_err(|error| error.to_string())?;
    let strings = { xml.root_element().descendants() }.filter(|node| node.has_tag_name("string"));
    let read = strings.map(|node| {
        let part = |name: &str| {
            let part = node.children().find(|child| child.has_tag_name(name));
            let part = part.ok_or_else(|| format!("a text has no {name}"))?;
            let inside = part.descendants().filter(|inside| inside.is_text());
            Ok::<String, String>(inside.filter_map(|inside| inside.text()).collect())
        };
        let id = part("id")?;
        let number = id.trim().parse();
        let number = number.map_err(|_| format!("a text has no number but {id:?}"))?;
        Ok((number, part("data")?.encode_utf16().collect()))
    });
    read.collect()
}

/// A text of a table.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub id: i32,
    /// 1 for one that the table has the letters of.
    pub flags: i32,
    pub letters: Option<Vec<u16>>,
}

/// Reads what follows a table's properties.
fn read(bytes: &[u8]) -> Result<Vec<Text>, String> {
    let mut r = Reader::new(bytes, 0);
    let mut entries = Vec::new();
    for _ in 0..r.count()? {
        entries.push((r.i32()?, r.i32()?, r.i32()?));
    }
    let mut nodes = Vec::new();
    for _ in 0..r.count()? {
        nodes.push(if r.u8()? == 0 {
            let (one, zero) = (r.u16()?, r.u16()?);
            Node::Branch([zero, one])
        } else {
            Node::Letter(r.u16()?)
        });
    }
    let mut all = Vec::new();
    for _ in 0..r.count()? {
        r.i32()?;
        let size = r.count()?;
        all.push(decode(&nodes, r.take(size)?)?);
    }
    let texts = entries.into_iter().map(|(id, flags, index)| {
        let letters = match flags {
            1 => {
                let known = usize::try_from(index).ok().and_then(|index| all.get(index));
                Some(
                    known
                        .ok_or_else(|| format!("the text {id} is missing"))?
                        .clone(),
                )
            }
            _ => None,
        };
        Ok(Text { id, flags, letters })
    });
    texts.collect()
}

/// A node of a table's Huffman tree, whose first is the root.
enum Node {
    /// The nodes that a bit 0 and a bit 1 lead to.
    Branch([u16; 2]),
    Letter(u16),
}

/// A text up to its zero. Each byte starts with its lowest bit.
fn decode(nodes: &[Node], bytes: &[u8]) -> Result<Vec<u16>, String> {
    let mut bits = { bytes.iter() }.flat_map(|byte| (0..8).map(move |bit| byte >> bit & 1));
    let mut letters = Vec::new();
    let mut at = 0;
    loop {
        match nodes.get(at).ok_or("its tree is damaged")? {
            Node::Letter(0) => return Ok(letters),
            Node::Letter(letter) => {
                letters.push(*letter);
                at = 0;
                if nodes.len() == 1 {
                    return Err("its tree is damaged".into());
                }
            }
            Node::Branch(next) => {
                let bit = bits.next().ok_or("a text does not end")?;
                at = usize::from(next[usize::from(bit)]);
            }
        }
    }
}

/// Writes a table as [`read`] reads it.
fn write(texts: &[Text]) -> Result<Vec<u8>, String> {
    // Mod Manager writes that where a text should be and is not.
    let none: Vec<u16> = "-1".encode_utf16().collect();
    let written = { texts.iter() }
        .filter(|text| text.flags != 0)
        .map(|text| text.letters.as_ref().unwrap_or(&none));
    let units: Vec<u16> = written
        .clone()
        .flat_map(|text| text.iter().copied().chain([0]))
        .collect();
    let (pairs, codes) = config::tree(&units);

    let mut out = Vec::new();
    put(&mut out, texts.len() as i32);
    let mut index = 0;
    for text in texts {
        put(&mut out, text.id);
        put(&mut out, text.flags);
        if text.flags == 0 {
            put(&mut out, if text.id > 0 { -1 } else { 0 });
        } else {
            put(&mut out, index);
            index += 1;
        }
    }
    put_tree(&mut out, &pairs)?;
    put(&mut out, index);
    for text in written {
        put(&mut out, text.len() as i32 + 1);
        let size = out.len();
        put(&mut out, 0);
        let bits = text.iter().chain([&0]).flat_map(|unit| &codes[unit]);
        for (at, &bit) in bits.enumerate() {
            if at % 8 == 0 {
                out.push(0);
            }
            if let Some(last) = out.last_mut() {
                *last |= u8::from(bit) << (at % 8);
            }
        }
        let length = (out.len() - size - 4) as i32;
        out[size..size + 4].copy_from_slice(&length.to_le_bytes());
    }
    Ok(out)
}

/// Writes the tree [`config::tree`] makes, its root first.
fn put_tree(out: &mut Vec<u8>, pairs: &[[i32; 2]]) -> Result<(), String> {
    let mut nodes = Vec::new();
    let mut count = 1_u16;
    let mut open = VecDeque::from([pairs.len() as i32 - 1]);
    while let Some(node) = open.pop_front() {
        if node < 0 {
            nodes.push(1);
            nodes.extend(((-1 - node) as u16).to_le_bytes());
            continue;
        }
        let [zero, one] = pairs[node as usize];
        open.extend([one, zero]);
        nodes.push(0);
        nodes.extend(count.to_le_bytes());
        nodes.extend((count + 1).to_le_bytes());
        count += 2;
        // The tools read the places as signed.
        if count > i16::MAX as u16 {
            return Err("it holds too many different letters".into());
        }
    }
    put(out, i32::from(count));
    out.extend(nodes);
    Ok(())
}

/// The texts of the table `index`.
pub fn table(package: &Package, index: i32) -> Result<Vec<Text>, String> {
    read(&Object::open(package, index)?.after)
}

/// Puts the texts of `xml` in the table at `path`: each takes the place of the one
/// with its number, or is added.
pub fn merge(package: &mut Package, path: &str, xml: &[u8]) -> Result<(), String> {
    let new = read_xml(xml)?;
    // Mod Manager leaves out a table that the package does not have.
    let Some(index) = package.find_export(path).filter(|_| !new.is_empty()) else {
        return Ok(());
    };
    if !package.class_name(index).eq_ignore_ascii_case("BioTlkFile") {
        return Err(format!("{path} is no table of texts"));
    }
    let mut object = Object::open(package, index)?;
    let mut texts = read(&object.after).map_err(|error| format!("{path}: {error}"))?;
    let mut known = HashMap::new();
    for (at, text) in texts.iter().enumerate() {
        known.entry(text.id).or_insert(at);
    }
    for (id, letters) in new {
        let at = *known.entry(id).or_insert(texts.len());
        match texts.get_mut(at) {
            Some(text) => text.letters = Some(letters),
            None => texts.push(Text {
                id,
                flags: 1,
                letters: Some(letters),
            }),
        }
    }
    // The game looks for a number in a table in that order, in which one below zero
    // counts as if it were not.
    texts.sort_by_key(|text| text.id & i32::MAX);
    object.after = write(&texts).map_err(|error| format!("{path}: {error}"))?;
    let count = Value::Int(texts.len() as i32);
    object.list.set(package, "m_nHashTableSize", count);
    object.save(package);
    Ok(())
}
