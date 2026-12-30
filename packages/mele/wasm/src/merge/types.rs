//! What the packages' own classes and structs say of their properties: a
//! property list alone does not say what an array holds, nor how a struct of
//! the engine lies in the file.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::package::{Name, Package, Reader};

/// What a property holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Int,
    Float,
    Bool,
    Byte,
    /// The enum's name.
    Enum(String),
    Name,
    Str,
    StringRef,
    Object,
    Delegate,
    Mask4,
    Map,
    /// The struct's name.
    Struct(String),
    Array(Box<Kind>),
}

#[derive(Clone, Debug)]
pub struct Property {
    pub name: Name,
    pub kind: Kind,
    pub transient: bool,
    /// How many values it holds in a row; 1 for most.
    pub count: usize,
}

/// A class or a struct: its base's name, and its own properties.
#[derive(Debug)]
pub struct Shape {
    pub base: String,
    pub own: Vec<Property>,
}

const TRANSIENT: u64 = 0x2000;

/// The structs whose values lie one after the other, with no property list.
const PLAIN: [&str; 29] = [
    "Vector",
    "Color",
    "LinearColor",
    "TwoVectors",
    "Vector4",
    "Vector2D",
    "Rotator",
    "Guid",
    "Plane",
    "Box",
    "Quat",
    "Matrix",
    "IntPoint",
    "ActorReference",
    "PolyReference",
    "AimComponent",
    "AimTransform",
    "AimOffsetProfile",
    "FontCharacter",
    "CoverReference",
    "CoverInfo",
    "CoverSlot",
    "BioRwBox",
    "RwVector2",
    "RwVector3",
    "RwVector4",
    "RwPlane",
    "RwQuat",
    "BioRwBox44",
];

pub fn is_plain(name: &str) -> bool {
    PLAIN.iter().any(|plain| plain.eq_ignore_ascii_case(name))
        // Only the second game has it.
        || name.eq_ignore_ascii_case("CovPosInfo")
}

type Properties = Rc<Vec<Property>>;

/// Where each class, struct and enum of some packages is described.
#[derive(Default)]
pub struct Types {
    classes: HashMap<String, Rc<Shape>>,
    structs: HashMap<String, Rc<Shape>>,
    enums: HashMap<String, Rc<Vec<Name>>>,
    lists: RefCell<HashMap<(String, bool), Properties>>,
}

impl Types {
    /// Reads every class of `package`. A later package's hides an earlier's.
    pub fn add(&mut self, package: &Package) -> Result<(), String> {
        self.add_all(package, true)
    }

    /// Reads what `package` says that is not known yet: one that brings
    /// objects often keeps only a part of a class.
    pub fn add_unknown(&mut self, package: &Package) -> Result<(), String> {
        self.add_all(package, false)
    }

    fn add_all(&mut self, package: &Package, replace: bool) -> Result<(), String> {
        self.lists.get_mut().clear();
        for index in 1..=package.exports.len() as i32 {
            let of = package.class_name(index);
            let default = package.export(index).is_some_and(|e| e.is_default());
            if default || !matches!(of, "Class" | "ScriptStruct" | "Enum") {
                continue;
            }
            let of = of.to_owned();
            self.read(package, index, &of, replace)
                .map_err(|error| format!("{} in {}: {error}", package.path(index), package.file))?;
        }
        Ok(())
    }

    /// Reads one class with all it holds, once a merge added or changed it.
    pub fn refresh(&mut self, package: &Package, class: i32) -> Result<(), String> {
        self.lists.get_mut().clear();
        self.read(package, class, "Class", true)?;
        for child in package.children(class) {
            let of = package.class_name(child).to_owned();
            if matches!(&*of, "ScriptStruct" | "Enum") {
                self.read(package, child, &of, true)?;
            }
        }
        Ok(())
    }

    fn read(
        &mut self,
        package: &Package,
        index: i32,
        of: &str,
        replace: bool,
    ) -> Result<(), String> {
        let name = package.object_name(index).to_string().to_ascii_lowercase();
        if !replace && (self.structs.contains_key(&name) || self.enums.contains_key(&name)) {
            return Ok(());
        }
        let data = package.data(index)?;
        let start = super::props::end(package, index, &data)?;
        // The base, then the next field.
        let mut r = Reader::new(&data, start + 8);
        if of == "Enum" {
            let count = r.count()?;
            let names = (0..count).map(|_| Ok(package.name([r.i32()?, r.i32()?])));
            self.enums
                .insert(name, Rc::new(names.collect::<Result<_, String>>()?));
            return Ok(());
        }
        let mut next = r.i32()?;
        let base = package.export(index).map_or(0, |e| e.superclass);
        let mut shape = Shape {
            base: package.object_name(base).to_string(),
            own: Vec::new(),
        };
        while next > 0 {
            let (property, after) = match property(package, next) {
                // A part of a class still names the rest it was taken from.
                Err(_) if !replace => break,
                read => read?,
            };
            shape.own.extend(property);
            next = after;
        }
        if let Some(known) = self.classes.get(&name).filter(|_| !replace) {
            shape.base.clone_from(&known.base);
            let new = |p: &Property| known.own.iter().all(|k| k.name != p.name);
            shape.own.retain(new);
            shape.own.extend(known.own.iter().cloned());
        }
        let shape = Rc::new(shape);
        if of == "Class" {
            self.classes.insert(name, shape);
        } else {
            self.structs.insert(name, shape);
        }
        Ok(())
    }

    pub fn class(&self, name: &str) -> Option<&Rc<Shape>> {
        self.classes.get(&name.to_ascii_lowercase())
    }

    pub fn structure(&self, name: &str) -> Option<&Rc<Shape>> {
        self.structs.get(&name.to_ascii_lowercase())
    }

    pub fn enumeration(&self, name: &str) -> Option<&Rc<Vec<Name>>> {
        self.enums.get(&name.to_ascii_lowercase())
    }

    /// Whether `class` is `base` or extends it.
    pub fn is_a(&self, class: &str, base: &str) -> bool {
        let mut class = class.to_owned();
        for _ in 0..64 {
            if class.eq_ignore_ascii_case(base) {
                return true;
            }
            match self.class(&class) {
                Some(shape) => class.clone_from(&shape.base),
                None => return false,
            }
        }
        false
    }

    /// The property `name` of a class, or of a struct, or of what it extends.
    pub fn property(&self, of: &str, name: &Name) -> Option<Property> {
        for table in [&self.classes, &self.structs] {
            let mut at = table.get(&of.to_ascii_lowercase());
            for _ in 0..64 {
                let Some(shape) = at else { break };
                if let Some(found) = shape.own.iter().find(|p| p.name == *name) {
                    return Some(found.clone());
                }
                at = table.get(&shape.base.to_ascii_lowercase());
            }
        }
        None
    }

    /// The values of a plain struct in the order they lie in the file: its
    /// own, then its base's. Transient ones are there in a class's defaults
    /// alone.
    pub fn values(&self, of: &str, transients: bool) -> Option<Rc<Vec<Property>>> {
        let key = (of.to_ascii_lowercase(), transients);
        if let Some(known) = self.lists.borrow().get(&key) {
            return Some(known.clone());
        }
        let mut values = Vec::new();
        let mut at = self.structs.get(&key.0);
        at?;
        while let Some(shape) = at {
            let own = shape.own.iter().filter(|p| transients || !p.transient);
            for property in own {
                values.extend(std::iter::repeat_n(property.clone(), property.count));
            }
            at = self.structs.get(&shape.base.to_ascii_lowercase());
        }
        let values = Rc::new(values);
        self.lists.borrow_mut().insert(key, values.clone());
        Some(values)
    }
}

/// Reads one field of a class or struct, and which comes after it.
fn property(package: &Package, index: i32) -> Result<(Option<Property>, i32), String> {
    let data = package.data(index)?;
    let mut r = Reader::new(&data, super::props::end(package, index, &data)? + 4);
    let next = r.i32()?;
    let of = package.class_name(index);
    if !of.ends_with("Property") {
        return Ok((None, next));
    }
    let count = r.i32()?;
    let flags = r.u64()?;
    // Its category, and an enum that gives the count.
    r.take(12)?;
    if flags & 0x20 != 0 {
        r.u16()?;
    }
    let name = |index: i32| package.object_name(index).to_string();
    let kind = match of {
        "IntProperty" => Kind::Int,
        "FloatProperty" => Kind::Float,
        "BoolProperty" => Kind::Bool,
        "NameProperty" => Kind::Name,
        "StrProperty" => Kind::Str,
        "StringRefProperty" => Kind::StringRef,
        "DelegateProperty" => Kind::Delegate,
        "BioMask4Property" => Kind::Mask4,
        "MapProperty" => Kind::Map,
        "ByteProperty" => match r.i32()? {
            0 => Kind::Byte,
            of => Kind::Enum(name(of)),
        },
        "StructProperty" => Kind::Struct(name(r.i32()?)),
        "ObjectProperty" | "ComponentProperty" | "ClassProperty" | "InterfaceProperty" => {
            Kind::Object
        }
        "ArrayProperty" => match property(package, r.i32()?)?.0 {
            Some(inner) => Kind::Array(Box::new(inner.kind)),
            None => {
                return Err(format!(
                    "the array {} holds no property",
                    package.path(index)
                ));
            }
        },
        other => return Err(format!("{} is a {other}", package.path(index))),
    };
    let property = Property {
        name: package.object_name(index),
        kind,
        transient: flags & TRANSIENT != 0,
        count: (count & 0xFFFF).max(1) as usize,
    };
    Ok((Some(property), next))
}
