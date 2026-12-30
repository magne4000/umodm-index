//! The values of properties, as a script gives them and as a package keeps
//! them.

use std::rc::Rc;

use super::super::package::{Name, Package, Reader, put, put_string};
use super::super::props;
use super::Result;
use super::library::{Library, flags};
use super::tree::*;

/// A property with its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Set {
    pub name: String,
    pub index: i32,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i32),
    Float(f32),
    Bool(bool),
    Byte(u8),
    /// The enum, and its value.
    Enum(String, String),
    Name(String),
    Text(String),
    StringRef(i32),
    /// An object of the package written to; and whether it is known as an
    /// interface.
    Object(i32, bool),
    Delegate(i32, String),
    /// Its name, whether its values lie with no name, and its values.
    Struct(String, bool, Vec<Set>),
    List(Vec<Value>),
    Bytes(Vec<u8>),
}

impl Library {
    /// What a value of this type starts as.
    fn blank(&self, of: &Type) -> Value {
        match of {
            Type::Int => Value::Int(0),
            Type::Float => Value::Float(0.0),
            Type::Bool => Value::Bool(false),
            Type::Byte | Type::Mask4 => Value::Byte(0),
            Type::Name => Value::Name("None".into()),
            Type::Str => Value::Text(String::new()),
            Type::StringRef => Value::StringRef(0),
            Type::Class(id) => Value::Object(0, self.class(*id).interface),
            Type::ClassOf(_) => Value::Object(0, false),
            Type::Enum(id) => {
                let of = self.enumeration(*id);
                Value::Enum(
                    of.name.clone(),
                    of.values.first().cloned().unwrap_or_default(),
                )
            }
            Type::Delegate(..) => Value::Delegate(0, "None".into()),
            Type::Array(_) => Value::List(Vec::new()),
            Type::Fixed(inner, _) => self.blank(inner),
            Type::Struct(id) => self.struct_value(*id, self.defaults(*id, false)),
            Type::Vector | Type::Rotator => Value::Struct(self.type_name(of), true, Vec::new()),
        }
    }

    pub fn struct_value(&self, id: StructId, sets: Vec<Set>) -> Value {
        let known = self.structure(id);
        Value::Struct(
            known.name.clone(),
            known.flags & flags::STRUCT_PLAIN != 0,
            sets,
        )
    }

    /// Every value of a struct with nothing set: its own, then its base's.
    pub fn blanks(&self, id: StructId, nested: bool) -> Vec<Set> {
        let known = self.structure(id);
        let mut sets = Vec::new();
        for var in known.vars.iter().map(|&id| self.var(id)) {
            if var.flags & flags::NATIVE != 0 {
                continue;
            }
            let (of, count) = match &var.of {
                Type::Fixed(inner, count) => (&**inner, *count),
                other => (other, 1),
            };
            for index in 0..count {
                let value = match of {
                    Type::Struct(id) if !nested => self.struct_value(*id, self.blanks(*id, false)),
                    of => self.blank(of),
                };
                sets.push(Set {
                    name: var.name.clone(),
                    index,
                    value,
                });
            }
        }
        if let Some(base) = known.parent {
            sets.extend(self.defaults(base, false));
        }
        sets
    }

    /// Every value of a struct as it starts. `kept`: without those no file
    /// keeps.
    pub fn defaults(&self, id: StructId, kept: bool) -> Vec<Set> {
        let mut sets = self.blanks(id, true);
        for set in self.structure(id).defaults.iter() {
            replace(&mut sets, set.clone());
        }
        if kept {
            sets.retain(|set| {
                let var = self.struct_var(id, &set.name);
                var.is_none_or(|var| self.var(var).flags & flags::TRANSIENT == 0)
            });
            for set in &mut sets {
                let of = self.struct_var(id, &set.name).map(|var| &self.var(var).of);
                if let (Value::Struct(_, _, inner), Some(Type::Struct(id))) = (&mut set.value, of) {
                    let known = self.defaults(*id, true);
                    inner.retain(|set| known.iter().any(|k| k.name == set.name));
                }
            }
        }
        sets
    }

    pub fn struct_var(&self, id: StructId, name: &str) -> Option<VarId> {
        let known = self.structure(id);
        let own = known
            .vars
            .iter()
            .find(|&&id| self.var(id).name.eq_ignore_ascii_case(name));
        own.copied()
            .or_else(|| known.parent.and_then(|base| self.struct_var(base, name)))
    }

    pub fn class_var(&self, id: ClassId, name: &str) -> Option<VarId> {
        self.parents(id).find_map(|id| {
            let vars = &self.class(id).vars;
            vars.iter()
                .copied()
                .find(|&id| self.var(id).name.eq_ignore_ascii_case(name))
        })
    }

    /// Reads what a struct starts with.
    pub fn read_defaults(&mut self, package: &Package, id: StructId, data: &[u8]) -> Result {
        let sets = self.read_sets(package, data, 0, id)?;
        let has_base = self.structure(id).parent.is_some();
        let set = if has_base {
            !sets.is_empty()
        } else {
            !self.is_blank(id, &sets)
        };
        let known = &mut self.structs[id.0 as usize];
        known.defaults = Rc::new(sets);
        known.starts_set = set;
        Ok(())
    }

    /// Whether every value is what the engine starts any variable with.
    fn is_blank(&self, id: StructId, sets: &[Set]) -> bool {
        sets.iter().all(|set| match &set.value {
            Value::Struct(name, _, inner) => {
                let of = self.struct_var(id, &set.name).map(|var| &self.var(var).of);
                let of = match of {
                    Some(Type::Struct(of)) => Some(*of),
                    Some(Type::Fixed(inner, _)) => match **inner {
                        Type::Struct(of) => Some(of),
                        _ => None,
                    },
                    _ => self.find_struct(name),
                };
                of.is_none_or(|of| self.is_blank(of, inner))
            }
            Value::Enum(of, value) => self
                .find_enum(of)
                .and_then(|of| self.enumeration(of).values.first())
                .is_some_and(|first| first == value),
            Value::Int(0) | Value::Bool(false) | Value::Byte(0) | Value::StringRef(0) => true,
            Value::Float(value) => *value == 0.0,
            Value::Name(name) => name == "None",
            Value::Text(text) => text.is_empty(),
            Value::Object(object, _) => *object == 0,
            Value::Delegate(_, name) => name == "None",
            Value::List(list) => list.is_empty(),
            _ => false,
        })
    }

    fn read_sets(
        &self,
        package: &Package,
        data: &[u8],
        start: usize,
        id: StructId,
    ) -> Result<Vec<Set>> {
        let (tags, _) = props::tags(package, data, start)?;
        let mut sets = Vec::new();
        for tag in tags {
            let name = tag.name.to_string();
            let Some(var) = self.struct_var(id, &name) else {
                continue;
            };
            let of = match &self.var(var).of {
                Type::Fixed(inner, _) => &**inner,
                other => other,
            };
            let mut r = Reader::new(&data[..tag.end], tag.value);
            let value = self.read_value(package, &mut r, of, false)?;
            sets.push(Set {
                name,
                index: tag.index,
                value,
            });
        }
        Ok(sets)
    }

    /// Reads a value. An object of another package is left out.
    fn read_value(
        &self,
        package: &Package,
        r: &mut Reader<'_>,
        of: &Type,
        plain: bool,
    ) -> Result<Value> {
        let name = |r: &mut Reader<'_>| -> Result<String> {
            Ok(package.name([r.i32()?, r.i32()?]).to_string())
        };
        Ok(match of {
            Type::Int => Value::Int(r.i32()?),
            Type::Float => Value::Float(f32::from_bits(r.u32()?)),
            Type::Bool => Value::Bool(r.u8()? != 0),
            Type::Byte | Type::Mask4 => Value::Byte(r.u8()?),
            Type::Enum(id) => Value::Enum(self.enumeration(*id).name.clone(), name(r)?),
            Type::Name => Value::Name(name(r)?),
            Type::Str => Value::Text(r.string()?),
            Type::StringRef => Value::StringRef(r.i32()?),
            Type::Class(_) | Type::ClassOf(_) => {
                r.i32()?;
                self.blank(of)
            }
            Type::Delegate(..) => {
                r.take(12)?;
                self.blank(of)
            }
            Type::Array(inner) => {
                let count = r.count()?;
                let items = (0..count).map(|_| self.read_value(package, r, inner, plain));
                Value::List(items.collect::<Result<_>>()?)
            }
            Type::Struct(id) => {
                let known = self.structure(*id);
                if !plain && known.flags & flags::STRUCT_PLAIN == 0 {
                    let sets = self.read_sets(package, r.bytes, r.at, *id)?;
                    let (_, end) = props::tags(package, r.bytes, r.at)?;
                    r.at = end;
                    return Ok(self.struct_value(*id, sets));
                }
                let mut sets = Vec::new();
                let mut base = Some(*id);
                while let Some(id) = base {
                    for var in self.structure(id).vars.iter().map(|&id| self.var(id)) {
                        if var.flags & flags::TRANSIENT != 0 {
                            continue;
                        }
                        let (of, count) = match &var.of {
                            Type::Fixed(inner, count) => (&**inner, *count),
                            other => (other, 1),
                        };
                        for index in 0..count {
                            let value = self.read_value(package, r, of, true)?;
                            sets.push(Set {
                                name: var.name.clone(),
                                index,
                                value,
                            });
                        }
                    }
                    base = self.structure(id).parent;
                }
                self.struct_value(*id, sets)
            }
            Type::Vector | Type::Rotator | Type::Fixed(..) => {
                return Err("a value is of an unknown type".into());
            }
        })
    }
}

/// Sets one property: in the place of the one it had, else last.
pub fn replace(sets: &mut Vec<Set>, set: Set) {
    let same =
        |known: &&mut Set| known.index == set.index && known.name.eq_ignore_ascii_case(&set.name);
    match sets.iter_mut().find(same) {
        Some(known) => *known = set,
        None => sets.push(set),
    }
}

fn put_name(package: &mut Package, out: &mut Vec<u8>, name: &str) {
    for part in package.put_name(&Name::parse(name)) {
        put(out, part);
    }
}

/// Writes a list of properties, with its end.
pub fn write_sets(package: &mut Package, out: &mut Vec<u8>, sets: &[Set]) {
    for set in sets {
        write_set(package, out, set);
    }
    put_name(package, out, "None");
}

/// Writes one property with what tells it apart.
pub fn write_set(package: &mut Package, out: &mut Vec<u8>, set: &Set) {
    let (kind, of) = match &set.value {
        Value::Int(_) => ("IntProperty", None),
        Value::Float(_) => ("FloatProperty", None),
        Value::Bool(_) => ("BoolProperty", None),
        Value::Byte(_) => ("ByteProperty", Some("None")),
        Value::Enum(of, _) => ("ByteProperty", Some(&**of)),
        Value::Name(_) => ("NameProperty", None),
        Value::Text(_) => ("StrProperty", None),
        Value::StringRef(_) => ("StringRefProperty", None),
        Value::Object(_, true) => ("InterfaceProperty", None),
        Value::Object(_, false) => ("ObjectProperty", None),
        Value::Delegate(..) => ("DelegateProperty", None),
        Value::Struct(of, _, _) => ("StructProperty", Some(&**of)),
        Value::List(_) | Value::Bytes(_) => ("ArrayProperty", None),
    };
    put_name(package, out, &set.name);
    put_name(package, out, kind);
    let size_at = out.len();
    put(out, 0);
    put(out, set.index);
    if let Some(of) = of {
        put_name(package, out, of);
    }
    let start = out.len();
    write_value(package, out, &set.value, false);
    // A boolean's byte does not count.
    let size = if matches!(set.value, Value::Bool(_)) {
        0
    } else {
        out.len() - start
    };
    out[size_at..size_at + 4].copy_from_slice(&(size as i32).to_le_bytes());
}

fn write_value(package: &mut Package, out: &mut Vec<u8>, value: &Value, plain: bool) {
    match value {
        Value::Int(value) | Value::StringRef(value) | Value::Object(value, _) => put(out, *value),
        Value::Float(value) => out.extend(value.to_le_bytes()),
        Value::Bool(value) => out.push(u8::from(*value)),
        Value::Byte(value) => out.push(*value),
        Value::Enum(_, value) | Value::Name(value) => put_name(package, out, value),
        Value::Text(value) => put_string(out, value, package.game),
        Value::Delegate(object, function) => {
            put(out, *object);
            put_name(package, out, function);
        }
        Value::Struct(_, is_plain, sets) if plain || *is_plain => {
            for set in sets {
                write_value(package, out, &set.value, true);
            }
        }
        Value::Struct(_, _, sets) => write_sets(package, out, sets),
        Value::List(values) => {
            put(out, values.len() as i32);
            for value in values {
                write_value(package, out, value, plain);
            }
        }
        Value::Bytes(bytes) => {
            put(out, bytes.len() as i32);
            out.extend(bytes);
        }
    }
}
