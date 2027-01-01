//! A package of the Legendary Edition: its names, its imports, its exports
//! and their data.
//!
//! The packages are large: 600 MB once decoded, for some. So the data of an
//! export is decoded when it is asked for, and a package is written with the
//! compressed chunks it was read with: only the tables and what changed are
//! compressed again, and umodm does that on every core ([`Parts`]).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ops::Range;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use super::oodle::{BLOCK, Decoder, compress};

const TAG: u32 = 0x9E2A_83C1;
/// What a chunk holds at most, unless one export is larger.
const CHUNK: usize = 0x10_0000;
const COMPRESSED: u32 = 0x0200_0000;
const COOKED: u32 = 0x0000_0008;
const OODLE: u32 = 0x400;
/// Where Mod Manager's tools keep the exports nothing uses any more.
const TRASH: &str = "ME3ExplorerTrashPackage";
const TRASH_GUID: [u8; 16] = [
    64, 209, 157, 195, 18, 36, 138, 115, 35, 230, 146, 203, 244, 44, 22, 158,
];
/// How many decoded blocks a package keeps at hand.
const KEPT: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Game {
    Le1,
    Le2,
    Le3,
}

impl Game {
    /// The game's short name, as mods write it: `LE1`.
    pub fn parse(name: &str) -> Option<Self> {
        match &*name.to_ascii_uppercase() {
            "LE1" => Some(Game::Le1),
            "LE2" => Some(Game::Le2),
            "LE3" => Some(Game::Le3),
            _ => None,
        }
    }

    /// Mass Effect 3 stores its names as UTF-16.
    fn wide(self) -> bool {
        self == Game::Le3
    }

    fn versions(self) -> (u16, u16) {
        match self {
            Game::Le1 => (684, 171),
            Game::Le2 => (684, 168),
            Game::Le3 => (685, 205),
        }
    }
}

/// A name with its number: `Foo_3` is `Foo` with the number 4.
#[derive(Clone, Debug)]
pub struct Name {
    pub text: Rc<str>,
    pub number: i32,
}

impl Name {
    pub fn new(text: &str, number: i32) -> Self {
        Self {
            text: text.into(),
            number,
        }
    }

    /// Reads `Foo_3`. A number with a leading zero is a part of the text.
    pub fn parse(instanced: &str) -> Self {
        if let Some((text, digits)) = instanced.rsplit_once('_')
            && !text.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
            && !(digits.len() > 1 && digits.starts_with('0'))
            && let Ok(number) = digits.parse::<i32>()
        {
            return Self::new(text, number + 1);
        }
        Self::new(instanced, 0)
    }

    pub fn is(&self, text: &str) -> bool {
        self.number == 0 && self.text.eq_ignore_ascii_case(text)
    }
}

impl PartialEq for Name {
    fn eq(&self, other: &Self) -> bool {
        self.number == other.number && self.text.eq_ignore_ascii_case(&other.text)
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.number {
            1.. => write!(f, "{}_{}", self.text, self.number - 1),
            _ => f.write_str(&self.text),
        }
    }
}

/// An object of another package. Indexes are into the package's names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Import {
    pub package: [i32; 2],
    pub class: [i32; 2],
    pub outer: i32,
    pub name: [i32; 2],
}

/// An object of this package.
#[derive(Clone, Debug)]
pub struct Export {
    /// Object indexes: an export's place from 1, an import's from -1, 0 for
    /// none.
    pub class: i32,
    pub superclass: i32,
    pub outer: i32,
    pub name: [i32; 2],
    pub archetype: i32,
    pub flags: u64,
    pub export_flags: u32,
    pub net_objects: Vec<i32>,
    pub guid: [u8; 16],
    pub package_flags: u32,
    size: usize,
    /// Where its data starts in the decoded file; 0 once it is not the
    /// file's any more. What its data says of places counts from there.
    offset: usize,
    /// Its data, once it is not the file's any more.
    data: Option<Vec<u8>>,
}

pub const FLAG_DEFAULT_OBJECT: u64 = 0x200;
pub const FLAG_ARCHETYPE: u64 = 0x400;
pub const FLAG_PUBLIC: u64 = 0x4_0000_0000;
pub const FLAG_STACK: u64 = 0x0200_0000_0000_0000;
/// Load for the client, the server and the editor.
pub const FLAGS_LOADED: u64 = 0x0007_0000_0000_0000;
pub const EXPORT_FORCED: u32 = 0x1;

impl Export {
    pub fn new(class: i32, superclass: i32, outer: i32, archetype: i32, data: Vec<u8>) -> Self {
        Self {
            class,
            superclass,
            outer,
            name: [0; 2],
            archetype,
            flags: FLAGS_LOADED,
            export_flags: 0,
            net_objects: Vec::new(),
            guid: [0; 16],
            package_flags: 0,
            size: data.len(),
            offset: 0,
            data: Some(data),
        }
    }

    pub fn is_default(&self) -> bool {
        self.flags & FLAG_DEFAULT_OBJECT != 0
    }

    pub fn has_stack(&self) -> bool {
        self.flags & FLAG_STACK != 0
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn offset(&self) -> usize {
        self.offset
    }
}

/// One compressed block: where it lies in the file, and its decoded size.
#[derive(Clone, Copy)]
struct Block {
    at: usize,
    packed: usize,
    size: usize,
}

/// A run of the decoded file.
#[derive(Clone)]
struct Chunk {
    start: usize,
    size: usize,
    /// Where it lies in the file, header included.
    at: usize,
    packed: usize,
    blocks: Vec<Block>,
}

/// The file a package was read from.
struct Source {
    bytes: Rc<Vec<u8>>,
    /// Empty for a package that is not compressed.
    chunks: Vec<Chunk>,
    cache: RefCell<Cache>,
}

/// A chunk, and a block of it.
type Place = (usize, usize);

struct Cache {
    decoder: Decoder,
    /// The last one asked for: most exports lie beside the one before.
    last: Option<(Place, Rc<Vec<u8>>)>,
    blocks: HashMap<Place, Rc<Vec<u8>>>,
    order: VecDeque<Place>,
}

impl Source {
    fn block(&self, chunk: usize, index: usize) -> Result<Rc<Vec<u8>>, String> {
        let mut cache = self.cache.borrow_mut();
        if let Some((_, block)) = cache.last.as_ref().filter(|(at, _)| *at == (chunk, index)) {
            return Ok(block.clone());
        }
        if let Some(block) = cache.blocks.get(&(chunk, index)).cloned() {
            cache.last = Some(((chunk, index), block.clone()));
            return Ok(block);
        }
        let Block { at, packed, size } = self.chunks[chunk].blocks[index];
        let packed = self
            .bytes
            .get(at..at + packed)
            .ok_or("unexpected end of file")?;
        let block = Rc::new(cache.decoder.block(packed, size)?);
        if cache.order.len() >= KEPT
            && let Some(old) = cache.order.pop_front()
        {
            cache.blocks.remove(&old);
        }
        cache.order.push_back((chunk, index));
        cache.blocks.insert((chunk, index), block.clone());
        cache.last = Some(((chunk, index), block.clone()));
        Ok(block)
    }

    fn read(&self, start: usize, size: usize) -> Result<Vec<u8>, String> {
        if self.chunks.is_empty() {
            let bytes = self.bytes.get(start..start + size);
            return Ok(bytes.ok_or("unexpected end of file")?.to_vec());
        }
        let mut out = Vec::with_capacity(size);
        let mut index = self.chunks.partition_point(|c| c.start + c.size <= start);
        let end = start + size;
        while start + out.len() < end {
            let chunk = self.chunks.get(index).ok_or("unexpected end of file")?;
            let mut at = chunk.start;
            for (i, block) in chunk.blocks.iter().enumerate() {
                let next = at + block.size;
                let here = start + out.len();
                if here >= at && here < next && here < end {
                    let block = self.block(index, i)?;
                    out.extend(&block[here - at..end.min(next) - at]);
                }
                at = next;
            }
            index += 1;
            if start + out.len() < end && self.chunks.get(index).is_none_or(|c| c.start != at) {
                return Err("data lies between two chunks".into());
            }
        }
        Ok(out)
    }
}

/// The parts of the header that a merge leaves alone.
#[derive(Clone)]
struct Header {
    /// Up to and with the package's flags' four bytes.
    folder: Vec<u8>,
    flags: u32,
    kind: Option<i32>,
    guid: [u8; 16],
    net_objects: i32,
    /// The engine's and the cooker's versions, and two of BioWare's.
    versions: [i32; 4],
    source: u32,
    cooked_with: Vec<String>,
}

pub struct Package {
    /// The file's name without its extension: some objects are named by it.
    pub file: String,
    pub game: Game,
    pub names: Vec<Rc<str>>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
    header: Header,
    source: Source,
    /// Made when something looks for a name: most packages are only read from.
    by_name: RefCell<Option<HashMap<Box<str>, i32>>>,
    by_path: RefCell<Option<HashMap<Box<str>, i32>>>,
    children: RefCell<Option<HashMap<i32, Vec<i32>>>>,
}

/// Reads little-endian values.
pub struct Reader<'a> {
    pub bytes: &'a [u8],
    pub at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8], at: usize) -> Self {
        Self { bytes, at }
    }

    pub fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(count)
            .filter(|&end| end <= self.bytes.len());
        let end =
            end.ok_or_else(|| format!("unexpected end of file ({count} bytes at {})", self.at))?;
        let taken = &self.bytes[self.at..end];
        self.at = end;
        Ok(taken)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        Ok(self.take(N)?.try_into().unwrap())
    }

    pub fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    pub fn u16(&mut self) -> Result<u16, String> {
        self.array().map(u16::from_le_bytes)
    }

    pub fn i32(&mut self) -> Result<i32, String> {
        self.array().map(i32::from_le_bytes)
    }

    pub fn u32(&mut self) -> Result<u32, String> {
        self.array().map(u32::from_le_bytes)
    }

    pub fn u64(&mut self) -> Result<u64, String> {
        self.array().map(u64::from_le_bytes)
    }

    pub fn count(&mut self) -> Result<usize, String> {
        let at = self.at;
        let count = self.i32()?;
        usize::try_from(count).map_err(|_| format!("a count of {count} at {at}"))
    }

    /// A string: Latin-1 when its length is positive, UTF-16 when negative.
    pub fn string(&mut self) -> Result<String, String> {
        let length = self.i32()?;
        let text = if length < 0 {
            let bytes = self.take((length as i64).unsigned_abs() as usize * 2)?;
            let units = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes([b[0], b[1]]));
            char::decode_utf16(units)
                .map(|c| c.unwrap_or('\u{FFFD}'))
                .collect()
        } else {
            self.take(length as usize)?
                .iter()
                .map(|&b| char::from(b))
                .collect::<String>()
        };
        Ok(text.strip_suffix('\0').map(str::to_owned).unwrap_or(text))
    }
}

pub fn put(out: &mut Vec<u8>, value: i32) {
    out.extend(value.to_le_bytes());
}

fn put_latin(out: &mut Vec<u8>, text: &str) {
    if text.is_empty() {
        return put(out, 0);
    }
    put(out, text.chars().count() as i32 + 1);
    out.extend(text.chars().map(|c| u8::try_from(c).unwrap_or(b'?')));
    out.push(0);
}

fn put_wide(out: &mut Vec<u8>, text: &str) {
    if text.is_empty() {
        return put(out, 0);
    }
    put(out, -(text.encode_utf16().count() as i32) - 1);
    out.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
}

/// Writes a string as the game's objects hold it.
pub fn put_string(out: &mut Vec<u8>, text: &str, game: Game) {
    if game.wide() || text.chars().any(|c| u32::from(c) > 0x7F) {
        put_wide(out, text);
    } else {
        put_latin(out, text);
    }
}

impl Package {
    pub fn read(file: &str, bytes: Rc<Vec<u8>>) -> Result<Self, String> {
        Self::parse(file, bytes)
            .map_err(|error| format!("{file} is damaged or not supported: {error}"))
    }

    fn parse(file: &str, bytes: Rc<Vec<u8>>) -> Result<Self, String> {
        let mut r = Reader::new(&bytes, 0);
        if r.u32()? != TAG {
            return Err("it is not a package".into());
        }
        let versions = (r.u16()?, r.u16()?);
        let game = [Game::Le1, Game::Le2, Game::Le3]
            .into_iter()
            .find(|game| game.versions() == versions)
            .ok_or_else(|| format!("it is not for the Legendary Edition (version {versions:?})"))?;
        r.i32()?;
        let folder = r.at;
        r.string()?;
        let folder = bytes[folder..r.at].to_vec();
        let flags = r.u32()?;
        let kind = (game == Game::Le3 && flags & COOKED != 0)
            .then(|| r.i32())
            .transpose()?;
        let (name_count, name_at) = (r.count()?, r.count()?);
        let (export_count, export_at) = (r.count()?, r.count()?);
        let (import_count, import_at) = (r.count()?, r.count()?);
        r.take(5 * 4)?;
        let guid = r.array()?;
        let generations = r.count()?;
        let mut net_objects = 0;
        for i in 0..generations {
            let [_, _, objects] = [r.i32()?, r.i32()?, r.i32()?];
            if i == 0 {
                net_objects = objects;
            }
        }
        let versions = [r.i32()?, r.i32()?, r.i32()?, r.i32()?];
        let compression = r.u32()?;
        let chunk_count = r.count()?;
        if chunk_count > 0 && compression != OODLE {
            return Err(format!(
                "it is compressed with an unknown codec, {compression:#x}"
            ));
        }
        let mut chunks = Vec::with_capacity(chunk_count);
        for _ in 0..chunk_count {
            let [start, size, at, packed] = [r.count()?, r.count()?, r.count()?, r.count()?];
            let mut c = Reader::new(&bytes, at);
            if c.u32()? != TAG {
                return Err(format!("the chunk at {at} has no header"));
            }
            let block = c.count()?;
            let (_, total) = (c.count()?, c.count()?);
            if block == 0 || total != size {
                return Err(format!("the chunk at {at} holds {total} bytes, not {size}"));
            }
            let count = size.div_ceil(block);
            let mut from = at + 16 + 8 * count;
            let mut blocks = Vec::with_capacity(count);
            for _ in 0..count {
                let (packed, size) = (c.count()?, c.count()?);
                blocks.push(Block {
                    at: from,
                    packed,
                    size,
                });
                from += packed;
            }
            chunks.push(Chunk {
                start,
                size,
                at,
                packed,
                blocks,
            });
        }
        chunks.sort_by_key(|chunk| chunk.start);
        let source_tag = r.u32()?;
        let cooked = r.count()?;
        let cooked_with = (0..cooked).map(|_| r.string()).collect::<Result<_, _>>()?;

        let source = Source {
            bytes: bytes.clone(),
            chunks,
            cache: RefCell::new(Cache {
                decoder: Decoder::new(),
                last: None,
                blocks: HashMap::new(),
                order: VecDeque::new(),
            }),
        };
        // The tables lie together, in this order, ahead of the data.
        let tables_end = Reader::new(&bytes, 8).count()?;
        if !(name_at <= import_at && import_at <= export_at && export_at <= tables_end) {
            return Err("its tables are not in the usual order".into());
        }
        let tables = source.read(name_at, tables_end - name_at)?;
        let mut r = Reader::new(&tables, 0);
        let mut names = Vec::with_capacity(name_count);
        for _ in 0..name_count {
            names.push(Rc::from(r.string()?));
        }
        r.at = import_at - name_at;
        let mut imports = Vec::with_capacity(import_count);
        for _ in 0..import_count {
            imports.push(Import {
                package: [r.i32()?, r.i32()?],
                class: [r.i32()?, r.i32()?],
                outer: r.i32()?,
                name: [r.i32()?, r.i32()?],
            });
        }
        r.at = export_at - name_at;
        let mut exports = Vec::with_capacity(export_count);
        for _ in 0..export_count {
            exports.push(Export {
                class: r.i32()?,
                superclass: r.i32()?,
                outer: r.i32()?,
                name: [r.i32()?, r.i32()?],
                archetype: r.i32()?,
                flags: r.u64()?,
                size: r.count()?,
                offset: r.count()?,
                export_flags: r.u32()?,
                net_objects: {
                    let count = r.count()?;
                    (0..count).map(|_| r.i32()).collect::<Result<_, _>>()?
                },
                guid: r.array()?,
                package_flags: r.u32()?,
                data: None,
            });
        }
        let known = |name: [i32; 2]| usize::try_from(name[0]).is_ok_and(|i| i < names.len());
        let entry = |at: i32| at <= export_count as i32 && at >= -(import_count as i32);
        if !imports
            .iter()
            .all(|i| known(i.package) && known(i.class) && known(i.name) && entry(i.outer))
            || !exports.iter().all(|e| {
                known(e.name)
                    && [e.class, e.superclass, e.outer, e.archetype].map(entry) == [true; 4]
            })
        {
            return Err("its tables name what it does not hold".into());
        }
        let package = Self {
            file: file.to_owned(),
            game,
            names,
            imports,
            exports,
            header: Header {
                folder,
                flags,
                kind,
                guid,
                net_objects,
                versions,
                source: source_tag,
                cooked_with,
            },
            source,
            by_name: RefCell::default(),
            by_path: RefCell::default(),
            children: RefCell::default(),
        };
        Ok(package)
    }

    pub fn find_name(&self, text: &str) -> Option<i32> {
        let mut table = self.by_name.borrow_mut();
        let table = table.get_or_insert_with(|| {
            let names = self.names.iter().zip(0..);
            names
                .map(|(name, index)| (name.to_ascii_lowercase().into_boxed_str(), index))
                .collect()
        });
        if text.bytes().any(|b| b.is_ascii_uppercase()) {
            table.get(text.to_ascii_lowercase().as_str()).copied()
        } else {
            table.get(text).copied()
        }
    }

    pub fn add_name(&mut self, text: &str) -> i32 {
        if let Some(index) = self.find_name(text) {
            return index;
        }
        let index = self.names.len() as i32;
        self.names.push(text.into());
        if let Some(table) = self.by_name.get_mut() {
            table.insert(text.to_ascii_lowercase().into(), index);
        }
        index
    }

    pub fn put_name(&mut self, name: &Name) -> [i32; 2] {
        [self.add_name(&name.text), name.number]
    }

    pub fn text(&self, index: i32) -> &str {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.names.get(i))
            .map_or("", |name| name)
    }

    pub fn name(&self, [index, number]: [i32; 2]) -> Name {
        let text = usize::try_from(index)
            .ok()
            .and_then(|i| self.names.get(i))
            .cloned();
        Name {
            text: text.unwrap_or_else(|| "".into()),
            number,
        }
    }

    pub fn is_entry(&self, index: i32) -> bool {
        index != 0 && index <= self.exports.len() as i32 && index >= -(self.imports.len() as i32)
    }

    pub fn export(&self, index: i32) -> Option<&Export> {
        usize::try_from(index)
            .ok()?
            .checked_sub(1)
            .and_then(|i| self.exports.get(i))
    }

    pub fn import(&self, index: i32) -> Option<&Import> {
        usize::try_from(-i64::from(index))
            .ok()?
            .checked_sub(1)
            .and_then(|i| self.imports.get(i))
    }

    pub fn outer(&self, index: i32) -> i32 {
        match index {
            0 => 0,
            1.. => self.export(index).map_or(0, |e| e.outer),
            _ => self.import(index).map_or(0, |i| i.outer),
        }
    }

    pub fn raw_name(&self, index: i32) -> [i32; 2] {
        match index {
            0 => [-1, 0],
            1.. => self.export(index).map_or([-1, 0], |e| e.name),
            _ => self.import(index).map_or([-1, 0], |i| i.name),
        }
    }

    /// An object's own name, `Foo_3`.
    pub fn object_name(&self, index: i32) -> Name {
        self.name(self.raw_name(index))
    }

    /// The name of an object's class, without its number.
    pub fn class_name(&self, index: i32) -> &str {
        match index {
            0 => "",
            1.. => match self.export(index).map_or(0, |e| e.class) {
                0 => "Class",
                class => self.text(self.raw_name(class)[0]),
            },
            _ => self.import(index).map_or("", |i| self.text(i.class[0])),
        }
    }

    /// An object's name with those of all it lies in: `SFXGame.BioPawn.Tick`.
    pub fn path(&self, index: i32) -> String {
        let mut parts = Vec::new();
        let mut at = index;
        while at != 0 && parts.len() < 64 {
            parts.push(self.object_name(at).to_string());
            at = self.outer(at);
        }
        parts.reverse();
        parts.join(".")
    }

    fn key(&self, index: i32) -> Box<str> {
        self.path(index).to_ascii_lowercase().into()
    }

    /// Every entry, the exports first: a later one with a known path hides
    /// the earlier.
    pub fn entries(&self) -> impl Iterator<Item = i32> + use<> {
        (1..=self.exports.len() as i32).chain((1..=self.imports.len() as i32).map(|i| -i))
    }

    pub fn find(&self, path: &str) -> Option<i32> {
        let mut table = self.by_path.borrow_mut();
        let table = table.get_or_insert_with(|| {
            // A path extends its outer's, which most often comes first.
            let mut paths: HashMap<i32, Rc<str>> = HashMap::new();
            fn path_of(
                p: &Package,
                at: i32,
                paths: &mut HashMap<i32, Rc<str>>,
                deep: u32,
            ) -> Rc<str> {
                if let Some(path) = paths.get(&at) {
                    return path.clone();
                }
                let name = p.object_name(at).to_string().to_ascii_lowercase();
                let path: Rc<str> = match p.outer(at) {
                    0 => name.into(),
                    _ if deep > 64 => name.into(),
                    outer => format!("{}.{name}", path_of(p, outer, paths, deep + 1)).into(),
                };
                paths.insert(at, path.clone());
                path
            }
            self.entries()
                .map(|at| (Box::from(&*path_of(self, at, &mut paths, 0)), at))
                .collect()
        });
        table.get(path.to_ascii_lowercase().as_str()).copied()
    }

    /// The object at `path` that is of `class`.
    pub fn find_class(&self, path: &str, class: &str) -> Option<i32> {
        let found = self.find(path)?;
        if self.class_name(found).eq_ignore_ascii_case(class) {
            return Some(found);
        }
        self.entries().find(|&at| {
            self.class_name(at).eq_ignore_ascii_case(class)
                && self.path(at).eq_ignore_ascii_case(path)
        })
    }

    pub fn find_export(&self, path: &str) -> Option<i32> {
        match self.find(path)? {
            found @ 1.. => Some(found),
            _ => {
                (1..=self.exports.len() as i32).find(|&at| self.path(at).eq_ignore_ascii_case(path))
            }
        }
    }

    pub fn find_import(&self, path: &str) -> Option<i32> {
        match self.find(path)? {
            found if found < 0 => Some(found),
            _ => (1..=self.imports.len() as i32)
                .map(|i| -i)
                .find(|&at| self.path(at).eq_ignore_ascii_case(path)),
        }
    }

    /// The exports that lie right in `index`, in the table's order.
    pub fn children(&self, index: i32) -> Vec<i32> {
        let mut children = self.children.borrow_mut();
        let children = children.get_or_insert_with(|| {
            let mut all: HashMap<i32, Vec<i32>> = HashMap::new();
            for (i, export) in self.exports.iter().enumerate() {
                all.entry(export.outer).or_default().push(i as i32 + 1);
            }
            all
        });
        children.get(&index).cloned().unwrap_or_default()
    }

    /// Adds an export; one that lies in another takes its export flags.
    pub fn add_export(&mut self, mut export: Export) -> i32 {
        if let Some(outer) = self.export(export.outer) {
            export.export_flags = outer.export_flags;
        }
        let outer = export.outer;
        self.exports.push(export);
        let index = self.exports.len() as i32;
        let key = self.key(index);
        if let Some(table) = self.by_path.get_mut() {
            table.insert(key, index);
        }
        if let Some(children) = self.children.get_mut() {
            children.entry(outer).or_default().push(index);
        }
        index
    }

    pub fn add_import(&mut self, import: Import) -> i32 {
        self.imports.push(import);
        let index = -(self.imports.len() as i32);
        let key = self.key(index);
        if let Some(table) = self.by_path.get_mut() {
            table.insert(key, index);
        }
        index
    }

    /// Gives an export with nothing in it another name and another place.
    pub fn place(&mut self, index: i32, outer: i32, name: [i32; 2]) {
        let old = self.key(index);
        let export = &mut self.exports[index as usize - 1];
        let was = std::mem::replace(&mut export.outer, outer);
        export.name = name;
        let new = self.key(index);
        if let Some(table) = self.by_path.get_mut() {
            if table.get(&old) == Some(&index) {
                table.remove(&old);
            }
            table.insert(new, index);
        }
        if let Some(children) = self.children.get_mut() {
            children
                .entry(was)
                .or_default()
                .retain(|&child| child != index);
            children.entry(outer).or_default().push(index);
        }
    }

    /// Empties an export and all that lies in it. An export cannot go: the
    /// others are known by their number. Mod Manager's tools keep such
    /// exports in one package, from where they are used again.
    pub fn trash(&mut self, index: i32) {
        for child in self.children(index) {
            self.trash(child);
        }
        let class = self
            .find("Core.Package")
            .unwrap_or_else(|| super::port::class_import(self, "Core", "Package"));
        let holder = self.find_export(TRASH);
        let [none, name] = ["None", if holder.is_some() { "Trash" } else { TRASH }]
            .map(|name| self.add_name(name));
        let mut data = Vec::new();
        for part in [-1, none, 0] {
            put(&mut data, part);
        }
        self.set_data(index, data);
        let export = &mut self.exports[index as usize - 1];
        export.class = class;
        export.superclass = 0;
        export.archetype = 0;
        export.guid = if holder.is_some() {
            [0; 16]
        } else {
            TRASH_GUID
        };
        export.flags &= !(FLAG_STACK | FLAG_ARCHETYPE | FLAG_DEFAULT_OBJECT);
        self.place(index, holder.unwrap_or(0), [name, 0]);
    }

    /// An export emptied before, to use again.
    pub fn take_trash(&mut self) -> Option<i32> {
        let holder = self.find_export(TRASH)?;
        Some(self.children(holder).first().copied().unwrap_or(holder))
    }

    /// To call once an entry changed its name or its place.
    pub fn moved(&mut self) {
        *self.by_path.get_mut() = None;
        *self.children.get_mut() = None;
    }

    pub fn data(&self, index: i32) -> Result<Cow<'_, [u8]>, String> {
        let export = self
            .export(index)
            .ok_or_else(|| format!("{}: no export {index}", self.file))?;
        match &export.data {
            Some(data) => Ok(Cow::Borrowed(data)),
            None => match self.source.read(export.offset, export.size) {
                Ok(data) => Ok(Cow::Owned(data)),
                Err(error) => Err(format!("{} in {}: {error}", self.path(index), self.file)),
            },
        }
    }

    pub fn set_data(&mut self, index: i32, data: Vec<u8>) {
        let export = &mut self.exports[index as usize - 1];
        export.size = data.len();
        export.offset = 0;
        export.data = Some(data);
    }

    pub fn is_forced(&self, mut index: i32) -> bool {
        while let Some(export) = self.export(index) {
            if export.export_flags & EXPORT_FORCED != 0 {
                return true;
            }
            index = export.outer;
        }
        false
    }

    /// The package an object belongs to once it is loaded.
    pub fn linker(&self, index: i32) -> String {
        let mut root = index;
        while self.outer(root) != 0 {
            root = self.outer(root);
        }
        let named = self.class_name(root) == "Package" && (root < 0 || self.is_forced(root));
        if named {
            self.object_name(root).to_string()
        } else {
            self.file.clone()
        }
    }

    fn tables(&self, offsets: &[usize], at: usize) -> Tables {
        let mut out = Vec::new();
        for name in &self.names {
            if self.game.wide() {
                put_wide(&mut out, name);
            } else {
                put_latin(&mut out, name);
            }
        }
        let imports = at + out.len();
        for import in &self.imports {
            let [p, c, n] = [import.package, import.class, import.name];
            for value in [p[0], p[1], c[0], c[1], import.outer, n[0], n[1]] {
                put(&mut out, value);
            }
        }
        let exports = at + out.len();
        for (export, &offset) in self.exports.iter().zip(offsets) {
            let e = export;
            for value in [
                e.class,
                e.superclass,
                e.outer,
                e.name[0],
                e.name[1],
                e.archetype,
            ] {
                put(&mut out, value);
            }
            out.extend(e.flags.to_le_bytes());
            put(&mut out, e.size as i32);
            put(&mut out, offset as i32);
            out.extend(e.export_flags.to_le_bytes());
            put(&mut out, e.net_objects.len() as i32);
            for &count in &e.net_objects {
                put(&mut out, count);
            }
            out.extend(e.guid);
            out.extend(e.package_flags.to_le_bytes());
        }
        // What each export depends on: the game reads none of it.
        let depends = at + out.len();
        out.resize(out.len() + 4 * self.exports.len(), 0);
        Tables {
            bytes: out,
            imports,
            exports,
            depends,
        }
    }

    /// The header, for tables that follow it at once, and where it lists `chunks`:
    /// without where each lies in the file, which [`Heads::finish`] adds.
    fn head(&self, tables: &Tables, at: usize, chunks: &[Written]) -> (Vec<u8>, usize) {
        let h = &self.header;
        let mut out = TAG.to_le_bytes().to_vec();
        let (version, licensee) = self.game.versions();
        out.extend(version.to_le_bytes());
        out.extend(licensee.to_le_bytes());
        let end = at + tables.bytes.len();
        put(&mut out, end as i32);
        out.extend(&h.folder);
        let flags = if chunks.is_empty() {
            h.flags & !COMPRESSED
        } else {
            h.flags | COMPRESSED
        };
        out.extend(flags.to_le_bytes());
        if let Some(kind) = h.kind {
            put(&mut out, kind);
        }
        for (count, offset) in [
            (self.names.len(), at),
            (self.exports.len(), tables.exports),
            (self.imports.len(), tables.imports),
            (tables.depends, end),
        ] {
            put(&mut out, count as i32);
            put(&mut out, offset as i32);
        }
        // No GUIDs of imports or exports, and no thumbnails.
        out.extend([0; 12]);
        out.extend(h.guid);
        for value in [
            1,
            self.exports.len() as i32,
            self.names.len() as i32,
            h.net_objects,
        ] {
            put(&mut out, value);
        }
        for value in h.versions {
            put(&mut out, value);
        }
        out.extend(if chunks.is_empty() { 0 } else { OODLE }.to_le_bytes());
        put(&mut out, chunks.len() as i32);
        let listed = out.len();
        for chunk in chunks {
            for value in [chunk.start, chunk.size, 0, 0] {
                put(&mut out, value as i32);
            }
        }
        out.extend(h.source.to_le_bytes());
        put(&mut out, h.cooked_with.len() as i32);
        for name in &h.cooked_with {
            put_string(&mut out, name, self.game);
        }
        (out, listed)
    }

    /// Where the tables start in the decoded file, whose header counts no
    /// chunk.
    fn tables_at(&self) -> usize {
        self.head(&Tables::default(), 0, &[]).0.len()
    }

    /// The package with nothing compressed, its exports in the table's order.
    pub fn write_plain(&self) -> Result<Vec<u8>, String> {
        let at = self.tables_at();
        let blank = vec![0; self.exports.len()];
        let mut next = at + self.tables(&blank, at).bytes.len();
        let offsets: Vec<usize> = self
            .exports
            .iter()
            .map(|e| {
                next += e.size;
                next - e.size
            })
            .collect();
        let tables = self.tables(&offsets, at);
        let (mut out, _) = self.head(&tables, at, &[]);
        out.extend(&tables.bytes);
        for (i, &offset) in offsets.iter().enumerate() {
            debug_assert_eq!(out.len(), offset);
            let index = i as i32 + 1;
            let mut data = self.data(index)?.into_owned();
            super::binary::rebase(self, index, &mut data, offset)?;
            out.extend(data);
        }
        Ok(out)
    }

    /// The package as the game reads it.
    pub fn write(&self) -> Result<Vec<u8>, String> {
        self.parts()?.file(&self.source.bytes)
    }

    /// What the package is made of, as the game reads it. The data lies in the
    /// table's order, as in every package of the games: Mass Effect 1 looks into a
    /// table whose cells it has not read yet, and stops, when they lie further on.
    pub fn parts(&self) -> Result<Parts, String> {
        if self.source.chunks.is_empty() {
            let plain = self.write_plain()?;
            return Package::read(&self.file, plain.into())?.pack();
        }
        // The tables grow or shrink, so all that follows moves.
        let at = self.tables_at();
        let blank = vec![0; self.exports.len()];
        let mut written = vec![Written {
            start: at,
            size: self.tables(&blank, at).bytes.len(),
            data: Data::Changed(Vec::new()),
        }];
        let mut offsets = Vec::with_capacity(self.exports.len());
        let mut gathered: Vec<u8> = Vec::new();
        while let Some(export) = self.exports.get(offsets.len()) {
            let first = offsets.len();
            let whole = self.whole_chunk(first);
            let full = gathered.len() + export.size > CHUNK;
            if !gathered.is_empty() && (whole.is_some() || full) {
                let size = gathered.len();
                add(
                    &mut written,
                    size,
                    Data::Changed(std::mem::take(&mut gathered)),
                );
            }
            let mut offset = end(&written) + gathered.len();
            if let Some((chunk, last)) = whole {
                offsets.extend(self.exports[first..last].iter().map(|e| {
                    offset += e.size;
                    offset - e.size
                }));
                let kept = Data::Kept(chunk.at..chunk.at + chunk.packed);
                add(&mut written, chunk.size, kept);
                continue;
            }
            let index = first as i32 + 1;
            let mut data = self.data(index)?.into_owned();
            super::binary::rebase(self, index, &mut data, offset)?;
            offsets.push(offset);
            gathered.extend(data);
        }
        if !gathered.is_empty() {
            add(&mut written, gathered.len(), Data::Changed(gathered));
        }
        let mut tables = self.tables(&offsets, at);
        let (head, listed) = self.head(&tables, at, &written);
        written[0].data = Data::Changed(std::mem::take(&mut tables.bytes));
        self.assemble(head, listed, written)
    }

    /// The compressed chunk that holds the data of the exports from place
    /// `first` on, to the place returned, all of it as it was read.
    fn whole_chunk(&self, first: usize) -> Option<(&Chunk, usize)> {
        let start = self.exports[first].offset;
        let chunks = &self.source.chunks;
        let chunk = &chunks[chunks.binary_search_by_key(&start, |c| c.start).ok()?];
        let mut next = start;
        for (place, export) in self.exports.iter().enumerate().skip(first) {
            if next == start + chunk.size {
                return Some((chunk, place));
            }
            let stays = export.data.is_none()
                && (export.size == 0 || export.offset == next)
                && !super::binary::holds_offsets(self, place as i32 + 1);
            if !stays || export.size > start + chunk.size - next {
                return None;
            }
            next += export.size;
        }
        (next == start + chunk.size).then_some((chunk, self.exports.len()))
    }

    /// A whole package that is not compressed, to compress.
    fn pack(&self) -> Result<Parts, String> {
        let at = self.tables_at();
        let offsets: Vec<usize> = self.exports.iter().map(|e| e.offset).collect();
        let tables = self.tables(&offsets, at);
        let mut written = Vec::new();
        let mut start = at;
        let mut end = at + tables.bytes.len();
        for export in &self.exports {
            if end > start && end + export.size - start > CHUNK {
                let bytes = self.source.bytes[start..end].to_vec();
                written.push(Written {
                    start,
                    size: end - start,
                    data: Data::Changed(bytes),
                });
                start = end;
            }
            end += export.size;
        }
        let bytes = self.source.bytes[start..end].to_vec();
        written.push(Written {
            start,
            size: end - start,
            data: Data::Changed(bytes),
        });
        let (head, listed) = self.head(&tables, at, &written);
        self.assemble(head, listed, written)
    }

    fn assemble(
        &self,
        start: Vec<u8>,
        listed: usize,
        written: Vec<Written>,
    ) -> Result<Parts, String> {
        if i32::try_from(end(&written)).is_err() {
            return Err(too_large(&self.file));
        }
        Ok(Parts::new(&self.file, start, listed, written))
    }

    /// The names an export's class goes by, from its own to `Object`, as far
    /// as this package tells.
    pub fn by_class(&self) -> BTreeMap<String, Vec<i32>> {
        let mut all: BTreeMap<String, Vec<i32>> = BTreeMap::new();
        for index in 1..=self.exports.len() as i32 {
            all.entry(self.class_name(index).to_owned())
                .or_default()
                .push(index);
        }
        all
    }
}

#[derive(Default)]
struct Tables {
    bytes: Vec<u8>,
    imports: usize,
    exports: usize,
    depends: usize,
}

/// A chunk to write, and where it starts decoded.
struct Written {
    start: usize,
    size: usize,
    data: Data,
}

enum Data {
    /// This range of the file the package was read from.
    Kept(Range<usize>),
    /// These bytes, to compress.
    Changed(Vec<u8>),
}

/// What a package is made of: a header that says where the chunks lie, then the
/// chunks, each a header that says how long its blocks are, then the blocks. Most
/// chunks are those the package was read with, and compressing the blocks of the
/// others is most of the work of a merge.
pub struct Parts {
    pub parts: Vec<Part>,
    pub heads: Heads,
}

pub enum Part {
    /// A header: [`Heads::finish`] makes it once all else is made.
    Head,
    /// A chunk, which is this range of the file the package was read from.
    Prior(Range<usize>),
    /// A block: what [`compress`] makes of these bytes.
    Block(Vec<u8>),
}

/// The headers, until how long each block is says what is in them.
#[derive(Serialize, Deserialize)]
pub struct Heads {
    file: String,
    /// The first bytes of the file.
    start: Vec<u8>,
    /// Where they list the chunks.
    listed: usize,
    /// By chunk, the decoded sizes of the blocks to compress; none in one that stays
    /// as it was.
    blocks: Vec<Vec<usize>>,
}

impl Parts {
    /// The parts that start with `start`, which lists the chunks `written` at `listed`.
    fn new(file: &str, start: Vec<u8>, listed: usize, written: Vec<Written>) -> Self {
        let mut parts = vec![Part::Head];
        let blocks = written.into_iter().map(|chunk| match chunk.data {
            Data::Kept(range) => {
                parts.push(Part::Prior(range));
                Vec::new()
            }
            Data::Changed(bytes) => {
                parts.push(Part::Head);
                let blocks = bytes.chunks(BLOCK);
                parts.extend(blocks.clone().map(|block| Part::Block(block.to_vec())));
                blocks.map(<[u8]>::len).collect()
            }
        });
        let heads = Heads {
            blocks: blocks.collect(),
            file: file.to_owned(),
            start,
            listed,
        };
        Self { parts, heads }
    }

    /// The whole package, `prior` being the file it was read from.
    pub fn file(self, prior: &[u8]) -> Result<Vec<u8>, String> {
        let made: Vec<Cow<'_, [u8]>> = { self.parts.iter() }
            .map(|part| match part {
                Part::Head => Cow::Borrowed(&[][..]),
                Part::Prior(range) => Cow::Borrowed(&prior[range.clone()]),
                Part::Block(bytes) => Cow::Owned(compress(bytes)),
            })
            .collect();
        let lengths: Vec<u64> = made.iter().map(|part| part.len() as u64).collect();
        let mut heads = self.heads.finish(&lengths)?.into_iter();
        let mut out = Vec::new();
        for (part, made) in self.parts.iter().zip(&made) {
            match part {
                Part::Head => out.extend(heads.next().unwrap_or_default()),
                _ => out.extend(&**made),
            }
        }
        Ok(out)
    }
}

impl Heads {
    /// Each header, in the order of the parts, which are `lengths` long in the file: 0
    /// for a header.
    pub fn finish(self, lengths: &[u64]) -> Result<Vec<Vec<u8>>, String> {
        let int = |value: u64| i32::try_from(value).map_err(|_| too_large(&self.file));
        let mut start = self.start;
        let mut next = start.len() as u64;
        let mut heads = Vec::new();
        // The first is the file's own.
        let mut lengths = lengths.iter().skip(1);
        let mut length = || lengths.next().copied().ok_or("a part has no length");
        for (i, blocks) in self.blocks.iter().enumerate() {
            let mut size = length()?;
            if !blocks.is_empty() {
                let packed = { blocks.iter() }
                    .map(|_| length())
                    .collect::<Result<Vec<u64>, _>>()?;
                let all: u64 = packed.iter().sum();
                let mut head = TAG.to_le_bytes().to_vec();
                let decoded: usize = blocks.iter().sum();
                for value in [BLOCK as u64, all, decoded as u64] {
                    put(&mut head, int(value)?);
                }
                for (&packed, &size) in packed.iter().zip(blocks) {
                    put(&mut head, int(packed)?);
                    put(&mut head, size as i32);
                }
                size = head.len() as u64 + all;
                heads.push(head);
            }
            let place = self.listed + 16 * i + 8;
            let entry = start.get_mut(place..place + 8);
            let (at, length) = entry.ok_or("a chunk has no place")?.split_at_mut(4);
            at.copy_from_slice(&int(next)?.to_le_bytes());
            length.copy_from_slice(&int(size)?.to_le_bytes());
            next += size;
        }
        int(next)?;
        heads.insert(0, start);
        Ok(heads)
    }
}

fn too_large(file: &str) -> String {
    format!("{file} would pass 2 GB, more than the game reads")
}

/// Where the decoded data of `written` ends.
fn end(written: &[Written]) -> usize {
    written.last().map_or(0, |c| c.start + c.size)
}

/// Puts a chunk behind the others.
fn add(written: &mut Vec<Written>, size: usize, data: Data) {
    written.push(Written {
        start: end(written),
        size,
        data,
    });
}
