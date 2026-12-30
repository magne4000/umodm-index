//! Reads what a class, a struct or one property starts with, as a script
//! writes it.

use super::super::package::{
    EXPORT_FORCED, Export, FLAG_DEFAULT_OBJECT, FLAG_PUBLIC, Name, Package, put,
};
use super::Result;
use super::emit::Finder;
use super::lex::{Kind as Tok, Source, Token};
use super::library::flags::*;
use super::objects::entry_of;
use super::outline::{Cursor, Scope};
use super::tree::*;
use super::values::{Set, Value, replace, write_sets};

/// An object declared among the defaults.
struct Object {
    name: String,
    class: ClassId,
    index: i32,
}

pub struct Defaults<'f, 'a, 's> {
    pub find: &'f mut Finder<'a>,
    /// The packages loaded before this one, where templates are found.
    pub below: &'f [Package],
    c: Cursor<'s>,
    /// The class the names of functions are looked up in.
    class: ClassId,
    objects: Vec<Object>,
    /// The variables no file keeps are left out.
    kept: bool,
    is_struct: bool,
}

impl<'f, 'a, 's> Defaults<'f, 'a, 's> {
    pub fn new(
        find: &'f mut Finder<'a>,
        below: &'f [Package],
        source: &'s Source,
        scope: &Scope,
        class: ClassId,
    ) -> Self {
        let c = Cursor::new(source, scope.tokens.clone());
        Self {
            find,
            below,
            c,
            class,
            objects: Vec::new(),
            kept: false,
            is_struct: false,
        }
    }

    /// Reads the values a struct starts with.
    pub fn structure(mut self, id: StructId) -> Result<Vec<Set>> {
        self.is_struct = true;
        self.sets(Holder::Struct(id))
    }

    /// Reads some properties of an object of a class.
    pub fn properties(mut self, class: ClassId) -> Result<Vec<Set>> {
        self.kept = true;
        self.sets(Holder::Class(class))
    }

    fn sets(&mut self, holder: Holder) -> Result<Vec<Set>> {
        let mut sets = Vec::new();
        while !self.c.at_end() {
            replace(&mut sets, self.set(holder)?);
            self.c.take_sign(";");
        }
        Ok(sets)
    }

    /// Reads a class's defaults into its default object, with the objects
    /// they declare.
    pub fn object(mut self, id: ClassId, export: i32, base: Option<(usize, i32)>) -> Result {
        let sets = self.level(id, export, base, true)?;
        let head = self
            .find
            .package
            .data(export)?
            .get(..4)
            .map_or(vec![0; 4], <[u8]>::to_vec);
        self.write(export, head, &sets, &[]);
        Ok(())
    }

    fn write(&mut self, export: i32, mut data: Vec<u8>, sets: &[Set], tail: &[u8]) {
        write_sets(self.find.package, &mut data, sets);
        data.extend(tail);
        self.find.package.set_data(export, data);
    }

    /// Reads the properties of one object, then those of the objects in it.
    fn level(
        &mut self,
        class: ClassId,
        export: i32,
        base: Option<(usize, i32)>,
        top: bool,
    ) -> Result<Vec<Set>> {
        let known = self.objects.len();
        let mut existing = self.find.package.children(export);
        let mut sets = Vec::new();
        let mut inner = Vec::new();
        while !self.c.at_end() {
            let next = self.c.peek(1).text.to_ascii_lowercase();
            if self.c.is_word("begin") && matches!(&*next, "object" | "template") {
                let is_template = next == "template";
                let object = self.declaration(class, top)?;
                let index = self.declare(&object, export, base, is_template, &mut existing)?;
                inner.push((object.scope, object.class, index));
                self.objects.push(Object {
                    name: object.name,
                    class: object.class,
                    index,
                });
                continue;
            }
            let set = self.set(Holder::Class(class))?;
            if !top && self.is_transient(class, &set.name) {
                return self.c.fail(
                    self.c.before().start,
                    &format!("no file keeps {}", set.name),
                );
            }
            replace(&mut sets, set);
            self.c.take_sign(";");
        }
        let was = std::mem::replace(&mut self.kept, true);
        for (scope, class, index) in inner {
            let source = self.c.source;
            let outside = std::mem::replace(&mut self.c, Cursor::new(source, scope));
            let base = self.template(index);
            let sets = self.level(class, index, base, false);
            self.c = outside;
            self.finish(class, index, &sets?)?;
        }
        self.kept = was;
        self.objects.truncate(known);
        for index in existing {
            self.find.package.trash(index);
        }
        Ok(sets)
    }

    fn is_transient(&self, class: ClassId, name: &str) -> bool {
        let var = self.find.lib.class_var(class, name);
        var.is_some_and(|var| self.find.lib.var(var).flags & TRANSIENT != 0)
    }

    /// The object below that `index` is made from.
    fn template(&self, index: i32) -> Option<(usize, i32)> {
        let package = &*self.find.package;
        find_below(self.below, package, package.export(index)?.archetype)
    }

    fn declaration(&mut self, within: ClassId, top: bool) -> Result<Declared> {
        let start = self.c.place();
        self.c.at += 2;
        let mut part = |word: &str| -> Result<Token> {
            if !self.c.take_word(word) {
                return self.c.fail(self.c.place(), &format!("{word}= is missing"));
            }
            self.c.need_sign("=")?;
            self.c.need_word(word)
        };
        let class_name = part("Class")?;
        let name = part("Name")?;
        let lib = self.find.lib;
        let Some(class) = lib.find_class(&class_name.text) else {
            return self.c.fail(
                class_name.start,
                &format!("no class {} exists", class_name.text),
            );
        };
        let outer = lib.parents(class).find_map(|id| lib.class(id).within);
        if let Some(outer) = outer.filter(|_| !top)
            && !lib.is_a(within, outer)
        {
            let what = format!("a {} lies in another class", class_name.text);
            return self.c.fail(class_name.start, &what);
        }
        if self
            .objects
            .iter()
            .any(|object| object.name.eq_ignore_ascii_case(&name.text))
        {
            return self
                .c
                .fail(name.start, &format!("there are two objects {}", name.text));
        }
        let from = self.c.at;
        let mut deep = 1;
        loop {
            if self.c.at_end() {
                return self.c.fail(start, "an object has no end");
            }
            let next = &self.c.peek(1).text;
            let marks =
                next.eq_ignore_ascii_case("object") || next.eq_ignore_ascii_case("template");
            deep += i32::from(marks && self.c.is_word("begin"));
            deep -= i32::from(marks && self.c.is_word("end"));
            if deep == 0 {
                break;
            }
            self.c.at += 1;
        }
        let scope = from..self.c.at;
        self.c.at += 2;
        Ok(Declared {
            name: name.text,
            class,
            scope,
        })
    }

    /// Finds or adds the object a declaration names.
    fn declare(
        &mut self,
        object: &Declared,
        outer: i32,
        base: Option<(usize, i32)>,
        is_template: bool,
        existing: &mut Vec<i32>,
    ) -> Result<i32> {
        let class = self.find.class(object.class);
        let package = &mut *self.find.package;
        let name = Name::parse(&object.name);
        let known = existing
            .iter()
            .position(|&index| package.object_name(index) == name);
        let index = match known {
            Some(at) => existing.remove(at),
            None => {
                let raw = package.put_name(&name);
                let mut export = Export::new(class, 0, outer, 0, vec![0; 4]);
                export.name = raw;
                package.add_export(export)
            }
        };
        let forced = package.exports[outer as usize - 1].export_flags & EXPORT_FORCED;
        let archetype = match base.filter(|_| is_template) {
            Some((place, base)) => {
                let from = &self.below[place];
                let path = format!("{}.{}", from.path(base), object.name);
                let of = &self.find.lib.class(object.class).name;
                let found = from
                    .find_export(&path)
                    .filter(|&found| from.class_name(found).eq_ignore_ascii_case(of));
                match found {
                    Some(_) => {
                        let above = package.exports[outer as usize - 1].archetype;
                        let path = format!("{}.{}", package.path(above), object.name);
                        let holder = package.object_name(package.outer(class)).to_string();
                        let of = package.object_name(class).to_string();
                        entry_of(package, &path, &of, &holder)
                    }
                    None => 0,
                }
            }
            None => 0,
        };
        let export = &mut package.exports[index as usize - 1];
        export.class = class;
        export.superclass = 0;
        export.export_flags = export.export_flags & !EXPORT_FORCED | forced;
        export.archetype = archetype;
        Ok(index)
    }

    /// Writes an object declared among the defaults, with what its class
    /// keeps after its properties.
    fn finish(&mut self, class: ClassId, index: i32, sets: &[Set]) -> Result {
        let lib = self.find.lib;
        let name = lib.class(class).name.clone();
        let blank = match &*name {
            "StaticMeshComponent"
            | "CoverMeshComponent"
            | "InteractiveFoliageComponent"
            | "SplineMeshComponent"
            | "FracturedStaticMeshComponent"
            | "FracturedSkinnedMeshComponent"
            | "BrushComponent"
            | "RB_BodySetup"
            | "DecalComponent"
            | "FluidSurfaceComponent"
            | "SoundCue" => 4,
            "DirectionalLightComponent"
            | "PointLightComponent"
            | "SkyLightComponent"
            | "SphericalHarmonicLightComponent"
            | "SpotLightComponent"
            | "DominantSpotLightComponent"
            | "DominantPointLightComponent"
            | "DominantDirectionalLightComponent" => 8,
            _ if lib.is_named(class, "BioPawn") => 4,
            "Material"
            | "MaterialInstanceConstant"
            | "StaticMesh"
            | "SkeletalMesh"
            | "Texture2D"
            | "AnimSequence"
            | "BioDynamicAnimSet"
            | "WwiseEvent"
            | "WwiseStream"
            | "WwiseBank"
            | "SoundNodeWave"
            | "FaceFXAsset"
            | "FaceFXAnimSet"
            | "ForceFeedbackWaveform" => {
                return Err(format!(
                    "a script cannot make a {name} among a class's defaults"
                ));
            }
            _ => 0,
        };
        let package = &mut *self.find.package;
        let mut data = Vec::new();
        if matches!(
            &*name,
            "DominantSpotLightComponent" | "DominantDirectionalLightComponent"
        ) {
            put(&mut data, 0);
        }
        if lib.is_component(class) {
            let own = package.exports[index as usize - 1].name;
            for part in [0, own[0], own[1]] {
                put(&mut data, part);
            }
        }
        put(&mut data, 0);
        self.write(index, data, sets, &vec![0; blank]);
        Ok(())
    }

    /// Reads one property with its value.
    fn set(&mut self, holder: Holder) -> Result<Set> {
        let name = self.c.need_word("a property's name")?;
        let lib = self.find.lib;
        let var = match holder {
            Holder::Class(class) => lib.class_var(class, &name.text),
            Holder::Struct(id) => lib.struct_var(id, &name.text),
        };
        let Some(var) = var else {
            let of = match holder {
                Holder::Class(class) => &lib.class(class).name,
                Holder::Struct(id) => &lib.structure(id).name,
            };
            return self
                .c
                .fail(name.start, &format!("{of} has no {}", name.text));
        };
        let mut of = lib.var(var).of.clone();
        let mut index = 0;
        if let Type::Fixed(inner, count) = &of {
            self.c.need_sign("[")?;
            let number = self
                .c
                .take(Tok::Int)
                .and_then(|token| token.text.parse::<i32>().ok());
            let Some(place) = number.filter(|place| place < count) else {
                return self
                    .c
                    .fail(name.start, &format!("{} has {count} places", name.text));
            };
            index = place;
            self.c.need_sign("]")?;
            of = (**inner).clone();
        }
        self.c.need_sign("=")?;
        let value = self.value(&of)?;
        Ok(Set {
            name: name.text,
            index,
            value,
        })
    }

    fn value(&mut self, of: &Type) -> Result<Value> {
        let at = self.c.place();
        let lib = self.find.lib;
        let bad = |this: &Self| {
            this.c.fail(
                at,
                &format!("a {} is asked here", this.find.lib.type_name(of)),
            )
        };
        if self.c.take_sign("{") {
            let Type::Struct(id) = of else {
                return bad(self);
            };
            let known = lib.structure(*id);
            // Only a struct the engine takes whole starts from its defaults.
            let whole = self.is_struct || known.flags & (STRUCT_ATOMIC | STRUCT_PLAIN) != 0;
            let mut sets = if whole {
                lib.defaults(*id, self.kept)
            } else {
                Vec::new()
            };
            while !self.c.take_sign("}") {
                replace(&mut sets, self.set(Holder::Struct(*id))?);
                if !self.c.take_sign(",") && !self.c.is_sign("}") {
                    return self.c.fail(self.c.place(), "a } is missing");
                }
            }
            return Ok(lib.struct_value(*id, sets));
        }
        if self.c.take_sign("(") {
            let Type::Array(inner) = of else {
                return bad(self);
            };
            let mut values = Vec::new();
            while !self.c.take_sign(")") {
                values.push(self.value(inner)?);
                if !self.c.take_sign(",") && !self.c.is_sign(")") {
                    return self.c.fail(self.c.place(), "a ) is missing");
                }
            }
            return Ok(Value::List(values));
        }
        let minus = self.c.take_sign("-");
        let literal = self.c.literal()?;
        if let Some(literal) = literal {
            let sign = if minus { -1 } else { 1 };
            return Ok(match (of, literal.node) {
                (Type::Float, Node::Int(value, _)) => Value::Float((value * sign) as f32),
                (Type::Float, Node::Float(value)) => Value::Float(value * sign as f32),
                (Type::Int, Node::Int(value, _)) => match i32::try_from(value * sign) {
                    Ok(value) => Value::Int(value),
                    Err(_) => return bad(self),
                },
                (Type::Byte | Type::Mask4, Node::Int(value, _)) => match u8::try_from(value * sign)
                {
                    Ok(value) => Value::Byte(value),
                    Err(_) => return bad(self),
                },
                _ if minus => return bad(self),
                (Type::Bool, Node::Bool(value)) => Value::Bool(value),
                (Type::Name, Node::Name(value)) => Value::Name(value),
                (Type::Str, Node::Text(value)) => Value::Text(value),
                (Type::StringRef, Node::StringRef(value)) => Value::StringRef(value),
                (Type::Class(id), Node::None { .. }) => Value::Object(0, lib.class(*id).interface),
                (Type::ClassOf(_), Node::None { .. }) => Value::Object(0, false),
                (Type::Delegate(..), Node::None { .. }) => Value::Delegate(0, "None".into()),
                (Type::Enum(id), Node::None { .. }) => {
                    Value::Enum(lib.enumeration(*id).name.clone(), "None".into())
                }
                (Type::Array(inner), Node::Text(text)) if **inner == Type::Byte => {
                    match decode(&text) {
                        Some(bytes) => Value::Bytes(bytes),
                        None => return bad(self),
                    }
                }
                _ => return bad(self),
            });
        }
        let word = self.c.need_word("a value")?;
        if minus {
            return bad(self);
        }
        if let Some(path) = self.c.take(Tok::Name) {
            return self.pointed(of, &word, &path);
        }
        if let Some(id) = lib.find_const(&word.text) {
            return self.constant(of, id, at);
        }
        match of {
            Type::Enum(id) => {
                let known = lib.enumeration(*id);
                let mut value = word;
                if value.text.eq_ignore_ascii_case(&known.name) && self.c.take_sign(".") {
                    value = self.c.need_word("the enum's value")?;
                }
                let found = known
                    .values
                    .iter()
                    .find(|v| v.eq_ignore_ascii_case(&value.text));
                match found {
                    Some(found) => Ok(Value::Enum(known.name.clone(), found.clone())),
                    None => bad(self),
                }
            }
            Type::Class(asked) => {
                let same = |object: &&Object| object.name.eq_ignore_ascii_case(&word.text);
                match self.objects.iter().rev().find(same) {
                    Some(object) if lib.is_a(object.class, *asked) => {
                        Ok(Value::Object(object.index, lib.class(*asked).interface))
                    }
                    _ => bad(self),
                }
            }
            Type::Delegate(asked, _) => match lib.find_func(self.class, &word.text) {
                Some(func) if lib.same_signature(func, *asked) => Ok(Value::Delegate(0, word.text)),
                _ => bad(self),
            },
            _ => bad(self),
        }
    }

    fn constant(&mut self, of: &Type, id: ConstId, at: usize) -> Result<Value> {
        let value = self.find.lib.constant(id).value.node.clone();
        Ok(match (of, value) {
            (Type::Float, Node::Int(value, _)) => Value::Float(value as f32),
            (Type::Float, Node::Float(value)) => Value::Float(value),
            (Type::Int, Node::Int(value, _)) => Value::Int(value as i32),
            (Type::Byte, Node::Int(value @ 0..=255, _)) => Value::Byte(value as u8),
            (Type::Bool, Node::Bool(value)) => Value::Bool(value),
            (Type::Name, Node::Name(value)) => Value::Name(value),
            (Type::Str, Node::Text(value)) => Value::Text(value),
            (Type::StringRef, Node::StringRef(value)) => Value::StringRef(value),
            _ => {
                let what = format!("a {} is asked here", self.find.lib.type_name(of));
                return self.c.fail(at, &what);
            }
        })
    }

    /// `Class'Path'`, or a function of that object.
    fn pointed(&mut self, of: &Type, word: &Token, path: &Token) -> Result<Value> {
        let lib = self.find.lib;
        let is_class = word.text.eq_ignore_ascii_case("class");
        let name = if is_class { path } else { word };
        let Some(class) = lib.find_class(&name.text) else {
            return self
                .c
                .fail(name.start, &format!("no class {} exists", name.text));
        };
        let index = if is_class {
            self.find.class(class)
        } else {
            let known = &lib.class(class).name;
            match self.find.package.find_class(&path.text, known) {
                Some(index) => index,
                None => {
                    let what = format!("the package holds no {known} {}", path.text);
                    return self.c.fail(path.start, &what);
                }
            }
        };
        let bad = |this: &Self| {
            this.c.fail(
                word.start,
                &format!("a {} is asked here", lib.type_name(of)),
            )
        };
        match of {
            Type::Class(asked) => {
                let fits = if is_class {
                    matches!(&*lib.class(*asked).name, "Class" | "Object")
                } else {
                    lib.is_a(class, *asked)
                };
                if fits {
                    Ok(Value::Object(index, lib.class(*asked).interface))
                } else {
                    bad(self)
                }
            }
            Type::ClassOf(asked) if is_class && lib.is_a(class, *asked) => {
                Ok(Value::Object(index, false))
            }
            Type::Delegate(asked, _) => {
                self.c.need_sign(".")?;
                let func = self.c.need_word("the function's name")?;
                let found = lib.find_func(class, &func.text);
                if !found.is_some_and(|found| lib.same_signature(found, *asked)) {
                    return bad(self);
                }
                let object = if is_class {
                    default_object(self.find.package, index)
                } else {
                    index
                };
                Ok(Value::Delegate(object, func.text))
            }
            _ => bad(self),
        }
    }
}

struct Declared {
    name: String,
    class: ClassId,
    scope: std::ops::Range<usize>,
}

#[derive(Clone, Copy)]
enum Holder {
    Class(ClassId),
    Struct(StructId),
}

/// Finds what an import points at in the packages below.
pub fn find_below(below: &[Package], package: &Package, import: i32) -> Option<(usize, i32)> {
    if import >= 0 {
        return None;
    }
    let path = package.path(import);
    let (file, inner) = path.split_once('.')?;
    below.iter().enumerate().find_map(|(i, from)| {
        let own = from
            .file
            .eq_ignore_ascii_case(file)
            .then(|| from.find_export(inner));
        Some((i, own.flatten().or_else(|| from.find_export(&path))?))
    })
}

/// The object a class's objects start from.
pub fn default_object(package: &mut Package, class: i32) -> i32 {
    let name = package.object_name(class).to_string();
    let outer = package.outer(class);
    let (path, holder) = if outer == 0 {
        (format!("Default__{name}"), package.file.clone())
    } else {
        let holder = package.object_name(outer).to_string();
        (format!("{}.Default__{name}", package.path(outer)), holder)
    };
    entry_of(package, &path, &name, &holder)
}

/// Adds the object a new class's objects start from, with nothing in it yet.
pub fn add_default(package: &mut Package, class: i32) -> i32 {
    let export = &package.exports[class as usize - 1];
    let (outer, forced) = (export.outer, export.export_flags & EXPORT_FORCED);
    let name = Name::parse(&format!("Default__{}", package.object_name(class)));
    let mut added = Export::new(class, 0, outer, 0, vec![0; 4]);
    added.name = package.put_name(&name);
    added.flags |= FLAG_DEFAULT_OBJECT | FLAG_PUBLIC;
    let index = package.add_export(added);
    package.exports[index as usize - 1].export_flags = forced;
    index
}

fn decode(text: &str) -> Option<Vec<u8>> {
    let digits = text.trim_end_matches('=').bytes().map(|byte| {
        Some(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        })
    });
    let digits = digits.collect::<Option<Vec<u8>>>()?;
    let mut out = Vec::new();
    for part in digits.chunks(4) {
        let bits = part
            .iter()
            .fold(0_u32, |bits, &digit| bits << 6 | u32::from(digit));
        let bits = bits << (6 * (4 - part.len()));
        out.extend(&bits.to_be_bytes()[1..part.len()]);
    }
    Some(out)
}
