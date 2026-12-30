//! The property list of an object: which of its bytes name something or point
//! at an object, and how to change one property.

use super::package::{Name, Package, Reader, put};
use super::types::{Kind, Types, is_plain};

/// What four bytes of an object's data are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// The index of a name; its number follows.
    Name,
    /// The index of an object.
    Object,
    /// Where another byte of this data lies in the file.
    Offset(usize),
    /// A function's place in the table of its class, in two bytes. The
    /// function's name lies before it.
    Place,
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub at: usize,
    pub what: What,
}

/// A class's own data and its defaults hold no component header.
const LIGHTS: [&str; 2] = [
    "DominantDirectionalLightComponent",
    "DominantSpotLightComponent",
];

/// Whether an object's class is a kind of component. Its data then starts
/// with the class that owns its template.
fn is_component(package: &Package, index: i32, types: Option<&Types>) -> bool {
    let class = package.class_name(index);
    match types {
        Some(types) if types.class(class).is_some() => types.is_a(class, "Component"),
        // Every component of the engine is named one.
        _ => {
            class.ends_with("Component")
                || class.starts_with("DistributionFloat")
                || class.starts_with("DistributionVector")
        }
    }
}

/// Where the class that owns the template lies in a component's data.
pub fn template_owner(
    package: &Package,
    index: i32,
    data: &[u8],
    types: &Types,
) -> Result<Option<usize>, String> {
    let export = package.export(index).ok_or("no such export")?;
    if export.has_stack() || export.is_default() || !is_component(package, index, Some(types)) {
        return Ok(None);
    }
    if LIGHTS.contains(&package.class_name(index)) {
        return Ok(Some(Reader::new(data, 0).count()? * 2 + 4));
    }
    Ok(Some(0))
}

/// Where the property list starts.
pub fn start(
    package: &Package,
    index: i32,
    data: &[u8],
    types: Option<&Types>,
) -> Result<usize, String> {
    let export = package.export(index).ok_or("no such export")?;
    if export.has_stack() {
        return Ok(30);
    }
    let mut start = 4;
    if !export.is_default() && is_component(package, index, types) {
        if LIGHTS.contains(&package.class_name(index)) {
            start += Reader::new(data, 0).count()? * 2 + 4;
        }
        start += 4;
        // A template in a class's defaults also holds its name.
        let mut outer = export.outer;
        while outer != 0 {
            let default = match package.export(outer) {
                Some(outer) => outer.is_default(),
                None => package.object_name(outer).text.starts_with("Default__"),
            };
            if default {
                start += 8;
                break;
            }
            outer = package.outer(outer);
        }
    }
    Ok(start)
}

/// One property of a list.
#[derive(Clone, Debug)]
pub struct Tag {
    pub name: Name,
    pub kind: String,
    /// The struct's or the enum's name.
    pub of: String,
    pub index: i32,
    /// Where the tag starts, where its value does, and where the next one
    /// does.
    pub at: usize,
    pub value: usize,
    pub end: usize,
}

/// Reads one tag; none at the list's end, past which the reader then is.
fn tag(package: &Package, r: &mut Reader<'_>) -> Result<Option<Tag>, String> {
    let at = r.at;
    let name = package.name([r.i32()?, r.i32()?]);
    if &*name.text == "None" {
        return Ok(None);
    }
    let kind = package.name([r.i32()?, r.i32()?]).text.to_string();
    if name.text.is_empty() || !kind.ends_with("Property") {
        return Err(format!("no property lies at {at}"));
    }
    let size = r.count()?;
    let index = r.i32()?;
    let mut of = String::new();
    let mut end = size;
    match &*kind {
        "StructProperty" | "ByteProperty" => of = package.name([r.i32()?, r.i32()?]).to_string(),
        "BoolProperty" => end = 1,
        _ => {}
    }
    let value = r.at;
    r.take(end)?;
    Ok(Some(Tag {
        name,
        kind,
        of,
        index,
        at,
        value,
        end: r.at,
    }))
}

/// Reads the tags from `start`, and where the list ends, past its `None`.
pub fn tags(package: &Package, data: &[u8], start: usize) -> Result<(Vec<Tag>, usize), String> {
    let mut r = Reader::new(data, start);
    let mut tags = Vec::new();
    while let Some(tag) = tag(package, &mut r)? {
        tags.push(tag);
    }
    Ok((tags, r.at))
}

/// Where the property list ends and the class's own data starts.
pub fn end_with(
    package: &Package,
    index: i32,
    data: &[u8],
    types: Option<&Types>,
) -> Result<usize, String> {
    if package.export(index).is_some_and(|e| e.class == 0) {
        return Ok(4);
    }
    let start = start(package, index, data, types)?;
    // Some objects of the engine have no list at all.
    if start + 8 > data.len() {
        return Ok(start.min(data.len()));
    }
    tags(package, data, start).map(|(_, end)| end)
}

pub fn end(package: &Package, index: i32, data: &[u8]) -> Result<usize, String> {
    end_with(package, index, data, None)
}

/// Collects the fields of property lists.
pub struct Walker<'a> {
    pub package: &'a Package,
    pub types: &'a Types,
    /// Where the data lay in the file, for what counts from the file's start.
    pub base: usize,
    pub fields: Vec<Field>,
}

impl Walker<'_> {
    pub fn name(&mut self, r: &mut Reader<'_>) -> Result<Name, String> {
        self.fields.push(Field {
            at: r.at,
            what: What::Name,
        });
        let raw = [r.i32()?, r.i32()?];
        if usize::try_from(raw[0]).is_ok_and(|i| i < self.package.names.len()) {
            Ok(self.package.name(raw))
        } else {
            Err(format!("no name {} at {}", raw[0], r.at - 8))
        }
    }

    pub fn object(&mut self, r: &mut Reader<'_>) -> Result<i32, String> {
        self.fields.push(Field {
            at: r.at,
            what: What::Object,
        });
        let index = r.i32()?;
        if index == 0 || self.package.is_entry(index) {
            Ok(index)
        } else {
            Err(format!("no object {index} at {}", r.at - 4))
        }
    }

    /// Walks a tagged list. `of`: the class or struct it belongs to.
    /// `defaults`: it lies in a class's or a struct's defaults.
    pub fn list(&mut self, r: &mut Reader<'_>, of: &str, defaults: bool) -> Result<(), String> {
        loop {
            let start = r.at;
            let Some(tag) = tag(self.package, r)? else {
                self.fields.push(Field {
                    at: start,
                    what: What::Name,
                });
                return Ok(());
            };
            let names = [start, start + 8];
            self.fields.extend(names.map(|at| Field {
                at,
                what: What::Name,
            }));
            if matches!(&*tag.kind, "StructProperty" | "ByteProperty") {
                self.fields.push(Field {
                    at: start + 24,
                    what: What::Name,
                });
            }
            r.at = tag.value;
            let kind = match &*tag.kind {
                "StructProperty" => Kind::Struct(tag.of.clone()),
                "ByteProperty" if tag.end - tag.value == 1 => Kind::Byte,
                "ByteProperty" => Kind::Enum(tag.of.clone()),
                "NameProperty" => Kind::Name,
                "ObjectProperty" | "InterfaceProperty" | "ComponentProperty" | "ClassProperty" => {
                    Kind::Object
                }
                "DelegateProperty" => Kind::Delegate,
                "ArrayProperty" => {
                    self.array(r, of, &tag, defaults)?;
                    Kind::Int
                }
                _ => Kind::Int,
            };
            match kind {
                Kind::Int | Kind::Byte => {}
                kind => self
                    .value(r, &kind, false, defaults)
                    .map_err(|e| format!("{}: {e}", tag.name))?,
            }
            r.at = tag.end;
        }
    }

    fn array(
        &mut self,
        r: &mut Reader<'_>,
        of: &str,
        tag: &Tag,
        defaults: bool,
    ) -> Result<(), String> {
        let count = r.count()?;
        let left = tag.end - r.at;
        if count == 0 || left == 0 {
            return Ok(());
        }
        let kind = match self.types.property(of, &tag.name).map(|p| p.kind) {
            Some(Kind::Array(kind)) => *kind,
            // A class of a DLC, for one, that no package at hand describes.
            _ if !left.is_multiple_of(count) || left / count != 4 && left / count != 8 => {
                return Err(format!("nothing says what {} in {of} holds", tag.name));
            }
            _ => return Err(format!("nothing says what {} in {of} holds", tag.name)),
        };
        for _ in 0..count {
            self.value(r, &kind, false, defaults)
                .map_err(|e| format!("{}: {e}", tag.name))?;
        }
        if r.at > tag.end {
            return Err(format!("{} passes its own end", tag.name));
        }
        Ok(())
    }

    /// Walks one value. `plain`: it lies in a plain struct, where every
    /// struct is plain and a boolean takes a byte.
    pub fn value(
        &mut self,
        r: &mut Reader<'_>,
        kind: &Kind,
        plain: bool,
        defaults: bool,
    ) -> Result<(), String> {
        match kind {
            Kind::Int | Kind::Float | Kind::StringRef => drop(r.take(4)?),
            Kind::Bool | Kind::Byte | Kind::Mask4 => drop(r.take(1)?),
            Kind::Enum(_) | Kind::Name => drop(self.name(r)?),
            Kind::Str => drop(r.string()?),
            Kind::Object => drop(self.object(r)?),
            Kind::Delegate => {
                self.object(r)?;
                self.name(r)?;
            }
            Kind::Map => return Err("a map cannot be read".into()),
            Kind::Struct(of) if plain || is_plain(of) => {
                let values = self.types.values(of, defaults);
                let values = values.ok_or_else(|| format!("nothing describes the struct {of}"))?;
                for value in values.iter() {
                    // Only the outermost struct keeps its transient values.
                    self.value(r, &value.kind, true, false)
                        .map_err(|e| format!("{}: {e}", value.name))?;
                }
            }
            Kind::Struct(of) => self.list(r, of, defaults)?,
            Kind::Array(kind) => {
                for _ in 0..r.count()? {
                    self.value(r, kind, true, false)?;
                }
            }
        }
        Ok(())
    }
}

/// A new value for a property.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i32),
    Float(f32),
    Bool(bool),
    Name(Name),
    Object(i32),
    /// The enum, and its value.
    Enum(Name, Name),
    Str(String),
    StringRef(i32),
    /// A whole value, tag included.
    Raw(Vec<u8>),
}

/// Writes a property's tag and value.
pub fn write(package: &mut Package, name: &Name, index: i32, value: &Value) -> Vec<u8> {
    let (kind, size) = match value {
        Value::Raw(bytes) => return bytes.clone(),
        Value::Int(_) => ("IntProperty", 4),
        Value::Float(_) => ("FloatProperty", 4),
        Value::Bool(_) => ("BoolProperty", 0),
        Value::Name(_) => ("NameProperty", 8),
        Value::Object(_) => ("ObjectProperty", 4),
        Value::Enum(..) => ("ByteProperty", 8),
        Value::Str(_) => ("StrProperty", 0),
        Value::StringRef(_) => ("StringRefProperty", 4),
    };
    let mut out = Vec::new();
    for part in package
        .put_name(name)
        .into_iter()
        .chain([package.add_name(kind), 0, size, index])
    {
        put(&mut out, part);
    }
    let names = |package: &mut Package, name: &Name, out: &mut Vec<u8>| {
        for part in package.put_name(name) {
            put(out, part);
        }
    };
    match value {
        Value::Int(value) | Value::Object(value) | Value::StringRef(value) => put(&mut out, *value),
        Value::Float(value) => out.extend(value.to_le_bytes()),
        Value::Bool(value) => out.push(u8::from(*value)),
        Value::Name(value) => names(package, value, &mut out),
        Value::Enum(of, value) => {
            names(package, of, &mut out);
            names(package, value, &mut out);
        }
        Value::Str(value) => {
            let start = out.len();
            super::package::put_string(&mut out, value, package.game);
            let size = (out.len() - start) as i32;
            out[16..20].copy_from_slice(&size.to_le_bytes());
        }
        Value::Raw(_) => {}
    }
    out
}

/// Sets one property in the list at `start`: in place of the one with its
/// name and index, else after the others. `path`: the structs it lies in,
/// outermost first. Returns the bytes the whole data then has.
#[allow(clippy::too_many_arguments)]
pub fn set(
    package: &mut Package,
    types: &Types,
    data: &[u8],
    start: usize,
    path: &[(Name, i32)],
    name: &Name,
    index: i32,
    value: &Value,
) -> Result<Vec<u8>, String> {
    let mut start = start;
    let mut sizes = Vec::new();
    for (i, (outer, at)) in path.iter().enumerate() {
        let (tags, _) = tags(package, data, start)?;
        let found = tags.iter().find(|t| t.name == *outer && t.index == *at);
        let found = found
            .filter(|t| t.kind == "StructProperty")
            .ok_or_else(|| {
                let known: Vec<String> = path[..=i]
                    .iter()
                    .map(|(name, _)| name.to_string())
                    .collect();
                format!("it has no struct {}", known.join("."))
            })?;
        if is_plain(&found.of) {
            let mut path = path[i + 1..].to_vec();
            path.push((name.clone(), index));
            return set_plain(package, types, data, found, &path, value);
        }
        sizes.push(found.at + 16);
        start = found.value;
    }
    let (tags, end) = tags(package, data, start)?;
    let known = tags.iter().find(|t| t.name == *name && t.index == index);
    let (from, to) = known.map_or((end - 8, end - 8), |t| (t.at, t.end));
    let written = write(package, name, index, value);
    let mut out = data[..from].to_vec();
    out.extend(&written);
    out.extend(&data[to..]);
    for at in sizes {
        let size = i32::from_le_bytes(out[at..at + 4].try_into().unwrap());
        let size = size + written.len() as i32 - (to - from) as i32;
        out[at..at + 4].copy_from_slice(&size.to_le_bytes());
    }
    Ok(out)
}

/// Sets one value in a plain struct, whose values only their places tell.
fn set_plain(
    package: &mut Package,
    types: &Types,
    data: &[u8],
    tag: &Tag,
    path: &[(Name, i32)],
    value: &Value,
) -> Result<Vec<u8>, String> {
    let mut of = tag.of.clone();
    let mut at = tag.value;
    for (i, (name, index)) in path.iter().enumerate() {
        let values = types.values(&of, false);
        let values = values.ok_or_else(|| format!("nothing describes the struct {of}"))?;
        let mut left = *index;
        let mut walker = Walker {
            package,
            types,
            base: 0,
            fields: Vec::new(),
        };
        let mut r = Reader::new(data, at);
        let mut found = None;
        for known in values.iter() {
            if known.name == *name {
                if left == 0 {
                    found = Some(&known.kind);
                    break;
                }
                left -= 1;
            }
            walker.value(&mut r, &known.kind, true, false)?;
        }
        let kind = found.ok_or_else(|| format!("a {of} has no {name}"))?;
        at = r.at;
        if let (Kind::Struct(inner), true) = (kind, i + 1 < path.len()) {
            of.clone_from(inner);
            continue;
        }
        let names = |package: &mut Package, name: &Name| {
            package
                .put_name(name)
                .iter()
                .flat_map(|part| part.to_le_bytes())
                .collect::<Vec<_>>()
        };
        let bytes = match (value, kind) {
            _ if i + 1 < path.len() => return Err(format!("{name} is no struct")),
            (Value::Int(v), Kind::Int)
            | (Value::Object(v), Kind::Object)
            | (Value::StringRef(v), Kind::StringRef) => v.to_le_bytes().to_vec(),
            (Value::Float(v), Kind::Float) => v.to_le_bytes().to_vec(),
            (Value::Bool(v), Kind::Bool) => vec![u8::from(*v)],
            (Value::Name(v), Kind::Name) | (Value::Enum(_, v), Kind::Enum(_)) => names(package, v),
            _ => return Err(format!("{name} takes another kind of value")),
        };
        let mut out = data.to_vec();
        out[at..at + bytes.len()].copy_from_slice(&bytes);
        return Ok(out);
    }
    Err("a property has no name".into())
}
