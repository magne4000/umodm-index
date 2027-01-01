//! An object's properties, taken apart to be changed and put back.

use super::package::{Name, Package, Reader, put, put_string};
use super::props::{self, Value};
use super::types::Types;

/// The lists whose items are structs, of those a merge changes.
const LISTS: [&str; 5] = [
    "OutputLinks",
    "Links",
    "VariableLinks",
    "PlotStreaming",
    "Elements",
];

pub struct Property {
    pub name: Name,
    /// Its tag.
    head: Vec<u8>,
    pub body: Body,
}

pub enum Body {
    Bytes(Vec<u8>),
    List(Vec<List>),
}

/// The properties of an object or of a struct, in order.
#[derive(Default)]
pub struct List(Vec<Property>);

impl List {
    fn read(package: &Package, data: &[u8], start: usize) -> Result<(Self, usize), String> {
        let (tags, end) = props::tags(package, data, start)?;
        let properties = tags.into_iter().map(|tag| {
            let body = if tag.kind == "ArrayProperty" && LISTS.iter().any(|name| tag.name.is(name))
            {
                let mut r = Reader::new(data, tag.value);
                let mut items = Vec::new();
                for _ in 0..r.count()? {
                    let (item, end) = Self::read(package, data, r.at)?;
                    items.push(item);
                    r.at = end;
                }
                Body::List(items)
            } else {
                Body::Bytes(data[tag.value..tag.end].to_vec())
            };
            Ok(Property {
                name: tag.name,
                head: data[tag.at..tag.value].to_vec(),
                body,
            })
        });
        Ok((Self(properties.collect::<Result<_, String>>()?), end))
    }

    pub fn write(&self, package: &mut Package, out: &mut Vec<u8>) {
        for property in &self.0 {
            let at = out.len();
            out.extend(&property.head);
            match &property.body {
                Body::Bytes(bytes) => out.extend(bytes),
                Body::List(items) => {
                    let start = out.len();
                    put(out, items.len() as i32);
                    items.iter().for_each(|item| item.write(package, out));
                    let size = (out.len() - start) as i32;
                    out[at + 16..at + 20].copy_from_slice(&size.to_le_bytes());
                }
            }
        }
        let none = package.add_name("None");
        put(out, none);
        put(out, 0);
    }

    pub fn get(&self, name: &str) -> Option<&Property> {
        self.0.iter().find(|property| property.name.is(name))
    }

    /// Its bytes, when it is no list of structs.
    pub fn bytes(&self, name: &str) -> Option<&[u8]> {
        match &self.get(name)?.body {
            Body::Bytes(bytes) => Some(bytes),
            Body::List(_) => None,
        }
    }

    /// An `int`, or an object's index.
    pub fn int(&self, name: &str) -> Option<i32> {
        Some(i32::from_le_bytes(self.bytes(name)?.try_into().ok()?))
    }

    pub fn name(&self, package: &Package, name: &str) -> Option<Name> {
        let mut r = Reader::new(self.bytes(name)?, 0);
        Some(package.name([r.i32().ok()?, r.i32().ok()?]))
    }

    pub fn text(&self, name: &str) -> Option<String> {
        Reader::new(self.bytes(name)?, 0).string().ok()
    }

    /// The items of a list of structs.
    pub fn items(&self, name: &str) -> &[List] {
        match self.get(name).map(|property| &property.body) {
            Some(Body::List(items)) => items,
            _ => &[],
        }
    }

    pub fn items_mut(&mut self, name: &str) -> Option<&mut Vec<List>> {
        let property = self.0.iter_mut().find(|property| property.name.is(name))?;
        match &mut property.body {
            Body::List(items) => Some(items),
            Body::Bytes(_) => None,
        }
    }

    /// The objects an array holds.
    pub fn objects(&self, name: &str) -> Vec<i32> {
        let bytes = self.bytes(name).unwrap_or_default();
        let ints = bytes
            .as_chunks()
            .0
            .iter()
            .map(|&int| i32::from_le_bytes(int));
        ints.skip(1).collect()
    }

    pub fn remove(&mut self, name: &str) {
        self.0.retain(|property| !property.name.is(name));
    }

    /// Takes the property `name` from another list.
    pub fn take(&mut self, mut from: List, name: &str) {
        if let Some(at) = from.0.iter().position(|property| property.name.is(name)) {
            self.put(from.0.swap_remove(at));
        }
    }

    /// In place of the one of its name, else after the others.
    pub fn put(&mut self, property: Property) {
        match self.0.iter_mut().find(|known| known.name == property.name) {
            Some(known) => *known = property,
            None => self.0.push(property),
        }
    }

    pub fn set(&mut self, package: &mut Package, name: &str, value: Value) {
        let name = Name::new(name, 0);
        let mut head = props::write(package, &name, 0, &value);
        // What the tag takes: 24 bytes, and an enum's name.
        let body = head.split_off(if matches!(value, Value::Enum(..)) {
            32
        } else {
            24
        });
        self.put(Property {
            name,
            head,
            body: Body::Bytes(body),
        });
    }

    /// Sets an array, whose bytes `body` are, its length included.
    pub fn set_array(&mut self, package: &mut Package, name: &str, body: Body) {
        let name = Name::new(name, 0);
        let size = if let Body::Bytes(bytes) = &body {
            bytes.len()
        } else {
            0
        };
        let [text, number] = package.put_name(&name);
        let mut head = Vec::new();
        for part in [
            text,
            number,
            package.add_name("ArrayProperty"),
            0,
            size as i32,
            0,
        ] {
            put(&mut head, part);
        }
        self.put(Property { name, head, body });
    }

    pub fn set_objects(&mut self, package: &mut Package, name: &str, objects: &[i32]) {
        let mut bytes = Vec::new();
        put(&mut bytes, objects.len() as i32);
        objects.iter().for_each(|&object| put(&mut bytes, object));
        self.set_array(package, name, Body::Bytes(bytes));
    }

    pub fn set_texts(&mut self, package: &mut Package, name: &str, texts: &[&str]) {
        let mut bytes = Vec::new();
        put(&mut bytes, texts.len() as i32);
        texts
            .iter()
            .for_each(|text| put_string(&mut bytes, text, package.game));
        self.set_array(package, name, Body::Bytes(bytes));
    }
}

/// An object, its properties apart from what comes before and after them.
pub struct Object {
    pub index: i32,
    before: Vec<u8>,
    pub list: List,
    pub after: Vec<u8>,
}

impl Object {
    pub fn open(package: &Package, index: i32) -> Result<Self, String> {
        let data = package.data(index)?;
        let start = props::start(package, index, &data, Some(&Types::default()))?;
        let (list, end) = List::read(package, &data, start)?;
        let (before, after) = (data[..start].to_vec(), data[end..].to_vec());
        Ok(Self {
            index,
            before,
            list,
            after,
        })
    }

    pub fn save(&self, package: &mut Package) {
        let mut data = self.before.clone();
        self.list.write(package, &mut data);
        data.extend(&self.after);
        package.set_data(self.index, data);
    }
}

/// Changes the properties of the object `index`.
pub fn change(
    package: &mut Package,
    index: i32,
    change: impl FnOnce(&mut Package, &mut List) -> Result<(), String>,
) -> Result<(), String> {
    let mut object = Object::open(package, index)?;
    change(package, &mut object.list)?;
    object.save(package);
    Ok(())
}

/// Sets one property of the object `index`.
pub fn set(package: &mut Package, index: i32, name: &str, value: Value) -> Result<(), String> {
    change(package, index, |package, list| {
        list.set(package, name, value);
        Ok(())
    })
}

/// Adds a copy of the export `index` beside it, under its name and the next
/// number no other has.
pub fn copy(package: &mut Package, index: i32) -> Result<i32, String> {
    let mut export = package.export(index).ok_or("no such export")?.clone();
    let mut name = package.object_name(index);
    let outer = match export.outer {
        0 => String::new(),
        outer => format!("{}.", package.path(outer)),
    };
    while package.find(&format!("{outer}{name}")).is_some() {
        name.number += 1;
    }
    let data = package.data(index)?.into_owned();
    export.name = package.put_name(&name);
    let added = package.add_export(export);
    package.set_data(added, data);
    Ok(added)
}
