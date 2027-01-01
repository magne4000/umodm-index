//! What the packages' own classes and structs say of their properties: a
//! property list alone does not say what an array holds, nor how a struct of
//! the engine lies in the file.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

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
    /// Packages whose classes are read when something asks for them: the games'
    /// own hold thousands, and a merge asks for a few.
    below: Rc<Vec<Package>>,
    /// Where each of theirs lies, by its name.
    places: Rc<Places>,
    classes: RefCell<Shapes>,
    structs: RefCell<Shapes>,
    enums: HashSet<String>,
    lists: RefCell<HashMap<(String, bool), Properties>>,
    /// Why one of those below does not read, once one did not.
    broken: RefCell<Option<String>>,
    /// What was asked of those below.
    asked: RefCell<BTreeSet<(Of, String)>>,
}

/// What a name is of, in the packages below.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
enum Of {
    Class,
    Struct,
    Enum,
}

/// All that some packages below were asked, and what tells their answers from
/// others: with the same answers, what was made with them comes out the same.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Said {
    asked: BTreeSet<(Of, String)>,
    answers: String,
}

type Shapes = HashMap<String, Rc<Shape>>;

#[derive(Default)]
struct Places {
    classes: HashMap<String, (usize, i32)>,
    structs: HashMap<String, (usize, i32)>,
    enums: HashSet<String>,
}

/// Each class, struct and enum of `package`, with what it is of the three.
fn described(package: &Package) -> impl Iterator<Item = (i32, &str)> {
    let all = (1..=package.exports.len() as i32).map(|index| (index, package.class_name(index)));
    all.filter(|&(index, of)| {
        matches!(of, "Class" | "ScriptStruct" | "Enum")
            && !package.export(index).is_some_and(|e| e.is_default())
    })
}

fn named(package: &Package, index: i32) -> String {
    let mut name = package.object_name(index).to_string();
    name.make_ascii_lowercase();
    name
}

fn unread(package: &Package, index: i32) -> impl FnOnce(String) -> String {
    move |error| format!("{} in {}: {error}", package.path(index), package.file)
}

impl Types {
    /// What `below` holds. A later package's hides an earlier's.
    pub fn over(below: Rc<Vec<Package>>) -> Self {
        let mut places = Places::default();
        for (at, package) in below.iter().enumerate() {
            for (index, of) in described(package) {
                let name = named(package, index);
                match of {
                    "Class" => drop(places.classes.insert(name, (at, index))),
                    "Enum" => drop(places.enums.insert(name)),
                    _ => drop(places.structs.insert(name, (at, index))),
                }
            }
        }
        Self {
            below,
            places: Rc::new(places),
            ..Self::default()
        }
    }

    /// What the packages below said so far; none when one of them does not read.
    pub fn said(&self) -> Option<Said> {
        let asked = self.asked.borrow().clone();
        let below = Self {
            below: self.below.clone(),
            places: self.places.clone(),
            ..Self::default()
        };
        below.say(asked)
    }

    /// Whether `below` would say the same as those that `said` is of.
    pub fn say_the_same(below: Rc<Vec<Package>>, said: Said) -> bool {
        let now = Self::over(below).say(said.asked.clone());
        now.is_some_and(|now| now == said)
    }

    /// What the packages below say when `asked`, with nothing above them.
    fn say(&self, asked: BTreeSet<(Of, String)>) -> Option<Said> {
        let mut answers = md5::Context::new();
        for (of, name) in &asked {
            let answer = match of {
                Of::Class => format!("{:?}", self.class(name)),
                Of::Struct => format!("{:?}", self.structure(name)),
                Of::Enum => self.places.enums.contains(name).to_string(),
            };
            answers.consume(format!("{of:?} {name} {answer}\n"));
        }
        self.check().ok()?;
        let answers = format!("{:x}", answers.finalize());
        Some(Said { asked, answers })
    }

    fn ask(&self, of: Of, name: &str) {
        self.asked.borrow_mut().insert((of, name.to_owned()));
    }

    /// The shape of `name`: what the packages above say, else those below.
    fn shape(&self, of: Of, name: &str) -> Option<Rc<Shape>> {
        let (known, places) = match of {
            Of::Class => (&self.classes, &self.places.classes),
            _ => (&self.structs, &self.places.structs),
        };
        let name = name.to_ascii_lowercase();
        if let Some(shape) = known.borrow().get(&name) {
            return Some(shape.clone());
        }
        self.ask(of, &name);
        let &(at, index) = places.get(&name)?;
        let package = &self.below[at];
        match shape(package, index, true).map_err(unread(package, index)) {
            Ok(shape) => {
                let shape = Rc::new(shape);
                known.borrow_mut().insert(name, shape.clone());
                Some(shape)
            }
            Err(error) => {
                self.broken.borrow_mut().get_or_insert(error);
                None
            }
        }
    }

    /// Fails when something asked for a class that does not read: what was made
    /// without it is wrong.
    pub fn check(&self) -> Result<(), String> {
        self.broken.borrow().clone().map_or(Ok(()), Err)
    }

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
        for (index, of) in described(package) {
            self.read(package, index, of, replace)
                .map_err(unread(package, index))?;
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
        let name = named(package, index);
        let known = |name: &String| {
            self.ask(Of::Struct, name);
            self.ask(Of::Enum, name);
            self.places.structs.contains_key(name)
                || self.places.enums.contains(name)
                || self.structs.borrow().contains_key(name)
                || self.enums.contains(name)
        };
        if !replace && known(&name) {
            return Ok(());
        }
        if of == "Enum" {
            enumeration(package, index)?;
            self.enums.insert(name);
            return Ok(());
        }
        let mut shape = shape(package, index, replace)?;
        if !replace && let Some(known) = self.class(&name) {
            shape.base.clone_from(&known.base);
            let new = |p: &Property| known.own.iter().all(|k| k.name != p.name);
            shape.own.retain(new);
            shape.own.extend(known.own.iter().cloned());
        }
        let kind = if of == "Class" {
            &self.classes
        } else {
            &self.structs
        };
        kind.borrow_mut().insert(name, Rc::new(shape));
        Ok(())
    }

    pub fn class(&self, name: &str) -> Option<Rc<Shape>> {
        self.shape(Of::Class, name)
    }

    fn structure(&self, name: &str) -> Option<Rc<Shape>> {
        self.shape(Of::Struct, name)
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
        let find = |table: &dyn Fn(&str) -> Option<Rc<Shape>>| {
            let mut at = table(of);
            for _ in 0..64 {
                let shape = at?;
                if let Some(found) = shape.own.iter().find(|p| p.name == *name) {
                    return Some(found.clone());
                }
                at = table(&shape.base);
            }
            None
        };
        find(&|name| self.class(name)).or_else(|| find(&|name| self.structure(name)))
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
        let mut at = Some(self.structure(&key.0)?);
        while let Some(shape) = at {
            let own = shape.own.iter().filter(|p| transients || !p.transient);
            for property in own {
                values.extend(std::iter::repeat_n(property.clone(), property.count));
            }
            at = self.structure(&shape.base);
        }
        let values = Rc::new(values);
        self.lists.borrow_mut().insert(key, values.clone());
        Some(values)
    }
}

/// Reads the class or the struct `index`. `whole`: all it names must be there; a
/// part of a class still names the rest it was taken from.
fn shape(package: &Package, index: i32, whole: bool) -> Result<Shape, String> {
    let data = package.data(index)?;
    // The base, then the next field.
    let mut r = Reader::new(&data, super::props::end(package, index, &data)? + 8);
    let mut next = r.i32()?;
    let base = package.export(index).map_or(0, |e| e.superclass);
    let mut shape = Shape {
        base: package.object_name(base).to_string(),
        own: Vec::new(),
    };
    while next > 0 {
        let (property, after) = match property(package, next) {
            Err(_) if !whole => break,
            read => read?,
        };
        shape.own.extend(property);
        next = after;
    }
    Ok(shape)
}

/// Checks that the enum `index` reads.
fn enumeration(package: &Package, index: i32) -> Result<(), String> {
    let data = package.data(index)?;
    let mut r = Reader::new(&data, super::props::end(package, index, &data)? + 8);
    let count = r.count()?;
    r.take(count.saturating_mul(8)).map(drop)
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
