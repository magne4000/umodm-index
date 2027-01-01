//! What the packages declare: their classes with all they hold, and the
//! rules by which a script's names find them.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::super::package::{Game, Package, Reader};
use super::super::props;
use super::Result;
use super::objects::ClassData;
use super::tree::*;

pub mod flags {
    pub const EDITABLE: u64 = 0x1;
    pub const CONST: u64 = 0x2;
    pub const EXPORT_OBJECT: u64 = 0x8;
    pub const OPTIONAL: u64 = 0x10;
    pub const NET: u64 = 0x20;
    pub const PARAMETER: u64 = 0x80;
    pub const OUT: u64 = 0x100;
    pub const SKIP: u64 = 0x200;
    pub const RETURN: u64 = 0x400;
    pub const COERCE: u64 = 0x800;
    pub const NATIVE: u64 = 0x1000;
    pub const TRANSIENT: u64 = 0x2000;
    pub const CONFIG: u64 = 0x4000;
    pub const LOCALIZED: u64 = 0x8000;
    pub const EDIT_INLINE: u64 = 0x80000;
    pub const NEEDS_CONSTRUCTOR: u64 = 0x400000;
    pub const COMPONENT: u64 = 0x4000000;
    pub const CROSS_LEVEL: u64 = 0x3000_0000_0000;

    pub const FINAL: u32 = 0x1;
    pub const DEFINED: u32 = 0x2;
    pub const ITERATOR: u32 = 0x4;
    pub const LATENT: u32 = 0x8;
    pub const PREFIX: u32 = 0x10;
    pub const FUNC_NET: u32 = 0x40;
    pub const FUNC_NATIVE: u32 = 0x400;
    pub const EVENT: u32 = 0x800;
    pub const OPERATOR: u32 = 0x1000;
    pub const STATIC: u32 = 0x2000;
    pub const HAS_OPTIONAL: u32 = 0x4000;
    pub const PRIVATE: u32 = 0x40000;
    pub const DELEGATE: u32 = 0x100000;
    pub const HAS_OUT: u32 = 0x400000;
    pub const HAS_DEFAULTS: u32 = 0x800000;

    pub const CLASS_CONFIG: u32 = 0x4;
    pub const CLASS_LOCALIZED: u32 = 0x20;
    pub const CLASS_NATIVE: u32 = 0x80;
    pub const CLASS_INTERFACE: u32 = 0x4000;
    pub const CLASS_INSTANCED: u32 = 0x20_0000;
    pub const CLASS_COMPONENTS: u32 = 0x80_0000;
    pub const CLASS_CROSS_LEVEL: u32 = 0x8000_0000;
    /// What a class takes from the one it extends.
    pub const CLASS_INHERIT: u32 = 0x4
        | 0x20
        | 0x40
        | 0x400
        | 0x4000_0000
        | 0x200
        | 0x80_0000
        | 0x0200_0000
        | 0x1000_0000
        | 0x20_0000
        | 0x8000_0000;

    pub const STRUCT_NATIVE: u32 = 0x1;
    pub const STRUCT_COMPONENTS: u32 = 0x4;
    pub const STRUCT_ATOMIC: u32 = 0x10 | 0x100;
    pub const STRUCT_PLAIN: u32 = 0x20 | 0x80;
}
use flags::*;

#[derive(Clone, Debug, Default)]
pub struct Class {
    pub name: String,
    /// Its path, with the package it lies in.
    pub path: String,
    pub parent: Option<ClassId>,
    pub within: Option<ClassId>,
    pub flags: u32,
    pub config: String,
    pub interfaces: Vec<ClassId>,
    pub interface: bool,
    pub structs: Vec<StructId>,
    pub enums: Vec<EnumId>,
    pub consts: Vec<ConstId>,
    pub vars: Vec<VarId>,
    pub funcs: Vec<FuncId>,
    pub states: Vec<StateId>,
    /// The functions its objects look up by number, in order.
    pub table: Vec<String>,
    /// `Class` and `Outer`, which every class has.
    pub own: Vec<VarId>,
}

#[derive(Clone, Debug)]
pub struct Struct {
    pub name: String,
    pub parent: Option<StructId>,
    pub flags: u32,
    pub vars: Vec<VarId>,
    pub structs: Vec<StructId>,
    pub outer: Outer,
    /// What its variables start with.
    pub defaults: Rc<Vec<super::values::Set>>,
    /// Whether one of them is not blank.
    pub starts_set: bool,
}

#[derive(Clone, Debug)]
pub struct Enum {
    pub name: String,
    pub values: Vec<String>,
    pub outer: Outer,
}

#[derive(Clone, Debug)]
pub struct Const {
    pub name: String,
    pub value: Expr,
}

#[derive(Clone, Debug)]
pub struct State {
    pub name: String,
    pub parent: Option<StateId>,
    pub flags: u32,
    pub ignores: u64,
    pub funcs: Vec<FuncId>,
    pub outer: ClassId,
}

#[derive(Clone, Debug)]
pub struct Func {
    pub name: String,
    pub flags: u32,
    pub native: u16,
    pub precedence: u8,
    /// How a script writes it, for an operator.
    pub friendly: Option<String>,
    pub result: Option<VarId>,
    pub parameters: Vec<VarId>,
    pub locals: Vec<VarId>,
    pub outer: Outer,
    /// The function it takes the place of.
    pub up: Option<FuncId>,
}

#[derive(Clone, Debug)]
pub struct Var {
    pub name: String,
    pub of: Type,
    pub flags: u64,
    /// The flags of what it lists.
    pub inner_flags: u64,
    pub category: String,
    pub outer: Outer,
}

/// An operator: the function behind it.
#[derive(Clone, Copy, Debug)]
pub struct Operator {
    pub func: FuncId,
}

#[derive(Clone, Copy, Debug)]
enum Global {
    Class(ClassId),
    Struct(StructId),
    Enum(EnumId),
    Const(ConstId),
}

#[derive(Clone, Default)]
pub struct Library {
    pub third: bool,
    pub classes: Vec<Class>,
    pub structs: Vec<Struct>,
    pub enums: Vec<Enum>,
    pub consts: Vec<Const>,
    pub funcs: Vec<Func>,
    pub states: Vec<State>,
    pub vars: Vec<Var>,
    pub operators: Vec<Operator>,
    globals: HashMap<String, Global>,
    /// By how they are written: before, between, after.
    fixes: [HashMap<String, Vec<OpId>>; 3],
    words: HashSet<String>,
}

macro_rules! get {
    ($($name:ident $id:ident $list:ident $of:ident;)*) => { $(
        pub fn $name(&self, id: $id) -> &$of {
            &self.$list[id.0 as usize]
        }
    )* };
}

pub const BEFORE: usize = 0;
pub const BETWEEN: usize = 1;
pub const AFTER: usize = 2;

impl Library {
    get! {
        class ClassId classes Class;
        structure StructId structs Struct;
        enumeration EnumId enums Enum;
        constant ConstId consts Const;
        func FuncId funcs Func;
        state StateId states State;
        var VarId vars Var;
        operator OpId operators Operator;
    }

    pub fn add_var(&mut self, var: Var) -> VarId {
        self.vars.push(var);
        VarId(self.vars.len() as u32 - 1)
    }

    pub fn add_func(&mut self, func: Func) -> FuncId {
        self.funcs.push(func);
        FuncId(self.funcs.len() as u32 - 1)
    }

    pub fn add_struct(&mut self, structure: Struct, global: bool) -> StructId {
        let id = StructId(self.structs.len() as u32);
        if global {
            self.globals
                .entry(key(&structure.name))
                .or_insert(Global::Struct(id));
        }
        self.structs.push(structure);
        id
    }

    pub fn add_enum(&mut self, value: Enum) -> EnumId {
        let id = EnumId(self.enums.len() as u32);
        self.globals
            .entry(key(&value.name))
            .or_insert(Global::Enum(id));
        self.enums.push(value);
        id
    }

    /// Adds an enum in the place of the one of its name.
    pub fn replace_enum(&mut self, value: Enum) -> EnumId {
        self.globals.remove(&key(&value.name));
        self.add_enum(value)
    }

    /// Adds a struct in the place of the one of its name.
    pub fn replace_struct(&mut self, structure: Struct) -> StructId {
        self.globals.remove(&key(&structure.name));
        self.add_struct(structure, true)
    }

    pub fn add_const(&mut self, value: Const) -> ConstId {
        let id = ConstId(self.consts.len() as u32);
        self.globals
            .entry(key(&value.name))
            .or_insert(Global::Const(id));
        self.consts.push(value);
        id
    }

    /// Adds a class unless one has its name.
    pub fn add_class(&mut self, class: Class) -> Option<ClassId> {
        let id = ClassId(self.classes.len() as u32);
        // Two packages hold this one, and Mod Manager takes the last.
        let last = class.name == "SFXGameEffect_DamageBonus";
        let slot = self.globals.entry(key(&class.name));
        match slot {
            std::collections::hash_map::Entry::Occupied(mut known) if last => {
                known.insert(Global::Class(id));
            }
            std::collections::hash_map::Entry::Occupied(_) => return None,
            std::collections::hash_map::Entry::Vacant(free) => {
                free.insert(Global::Class(id));
            }
        }
        self.classes.push(class);
        Some(id)
    }

    /// Gives a class the variables every class has.
    pub fn add_own(&mut self, id: ClassId) {
        let Some(root) = self.find_class("Object").filter(|&root| root != id) else {
            return;
        };
        let mut within = Some(id);
        let within = loop {
            let Some(class) = within.map(|id| self.class(id)) else {
                break root;
            };
            match class.within {
                Some(within) => break within,
                None => within = class.parent,
            }
        };
        let flags = CONST | NATIVE | 0x20000;
        let own =
            [("Class", Type::ClassOf(id)), ("Outer", Type::Class(within))].map(|(name, of)| {
                self.add_var(Var {
                    name: name.into(),
                    of,
                    flags,
                    inner_flags: 0,
                    category: "None".into(),
                    outer: Outer::Class(root),
                })
            });
        self.classes[id.0 as usize].own = own.to_vec();
    }

    pub fn find_class(&self, name: &str) -> Option<ClassId> {
        match self.globals.get(&key(name)) {
            Some(Global::Class(id)) => Some(*id),
            _ => None,
        }
    }

    pub fn find_struct(&self, name: &str) -> Option<StructId> {
        match self.globals.get(&key(name)) {
            Some(Global::Struct(id)) => Some(*id),
            _ => None,
        }
    }

    pub fn find_enum(&self, name: &str) -> Option<EnumId> {
        match self.globals.get(&key(name)) {
            Some(Global::Enum(id)) => Some(*id),
            _ => None,
        }
    }

    pub fn find_const(&self, name: &str) -> Option<ConstId> {
        match self.globals.get(&key(name)) {
            Some(Global::Const(id)) => Some(*id),
            _ => None,
        }
    }

    /// The type a name stands for anywhere.
    pub fn find_type(&self, name: &str) -> Option<Type> {
        let basic = match &*key(name) {
            "int" => Type::Int,
            "float" => Type::Float,
            "bool" => Type::Bool,
            "byte" => Type::Byte,
            "biomask4" => Type::Mask4,
            "name" => Type::Name,
            "string" => Type::Str,
            "stringref" => Type::StringRef,
            _ => match self.globals.get(&key(name))? {
                Global::Class(id) => Type::Class(*id),
                Global::Struct(id) => Type::Struct(*id),
                Global::Enum(id) => Type::Enum(*id),
                Global::Const(_) => return None,
            },
        };
        Some(basic)
    }

    /// Finds the type a declaration in `outer` names.
    pub fn resolve(&self, name: &TypeName, outer: Outer) -> Result<Type> {
        let missing = |name: &str| format!("no type named {name} exists");
        let near = |word: &str, structs: &[StructId], enums: &[EnumId]| {
            let same = |other: &str| other.eq_ignore_ascii_case(word);
            let found = structs.iter().find(|&&id| same(&self.structure(id).name));
            let found = found.map(|&id| Type::Struct(id));
            let other = enums.iter().find(|&&id| same(&self.enumeration(id).name));
            found.or(other.map(|&id| Type::Enum(id)))
        };
        let of = |class: ClassId, word: &str| {
            near(word, &self.class(class).structs, &self.class(class).enums)
        };
        Ok(match name {
            TypeName::Of(class, word) => {
                let found = self.find_class(class).and_then(|id| of(id, word));
                found.ok_or_else(|| missing(&format!("{class}.{word}")))?
            }
            TypeName::Word(word) => {
                let inner = match outer {
                    Outer::Struct(id) => near(word, &self.structure(id).structs, &[]),
                    _ => self.class_of(outer).and_then(|id| of(id, word)),
                };
                inner
                    .or_else(|| self.find_type(word))
                    .ok_or_else(|| missing(word))?
            }
            TypeName::ClassOf(class) => {
                Type::ClassOf(self.find_class(class).ok_or_else(|| missing(class))?)
            }
            TypeName::Array(inner) => Type::Array(Rc::new(self.resolve(inner, outer)?)),
            TypeName::Delegate(path) => {
                let (holder, name) = match path.rsplit_once('.') {
                    Some((holder, name)) => (self.find_class(holder), name),
                    None => (self.class_of(outer), &**path),
                };
                let found = holder.and_then(|class| self.member(Outer::Class(class), name, true));
                match found {
                    Some(Symbol::Func(func)) => Type::Delegate(func, false),
                    _ => return Err(missing(path)),
                }
            }
        })
    }

    /// The class around a declaration.
    pub fn class_of(&self, outer: Outer) -> Option<ClassId> {
        match outer {
            Outer::None => None,
            Outer::Class(id) => Some(id),
            Outer::Struct(id) => self.class_of(self.structure(id).outer),
            Outer::State(id) => Some(self.state(id).outer),
            Outer::Func(id) => self.class_of(self.func(id).outer),
        }
    }

    pub fn parents(&self, id: ClassId) -> impl Iterator<Item = ClassId> + '_ {
        std::iter::successors(Some(id), |&id| self.class(id).parent)
    }

    pub fn is_a(&self, id: ClassId, base: ClassId) -> bool {
        self.class(base).name.eq_ignore_ascii_case("Object")
            || self.parents(id).any(|id| id == base)
    }

    /// The same, by the base's name.
    pub fn is_named(&self, id: ClassId, base: &str) -> bool {
        self.parents(id)
            .any(|id| self.class(id).name.eq_ignore_ascii_case(base))
    }

    pub fn implements(&self, id: ClassId, interface: ClassId) -> bool {
        self.parents(id)
            .any(|id| self.class(id).interfaces.contains(&interface))
    }

    pub fn is_component(&self, id: ClassId) -> bool {
        self.is_named(id, "Component")
    }

    /// Finds what `name` stands for in `scope`, then in what holds it.
    /// `functions`: a variable by that name does not count.
    pub fn member(&self, scope: Outer, name: &str, functions: bool) -> Option<Symbol> {
        let var = |vars: &[VarId]| {
            let found = vars
                .iter()
                .find(|&&id| self.var(id).name.eq_ignore_ascii_case(name));
            found.filter(|_| !functions).map(|&id| Symbol::Var(id))
        };
        let func = |funcs: &[FuncId]| {
            let found = funcs
                .iter()
                .find(|&&id| self.func(id).name.eq_ignore_ascii_case(name));
            found.map(|&id| Symbol::Func(id))
        };
        match scope {
            Outer::None => None,
            Outer::Func(id) => {
                let known = self.func(id);
                let own = var(&known.parameters)
                    .or_else(|| var(&known.locals))
                    .or_else(|| known.result.and_then(|result| var(&[result])));
                own.or_else(|| self.member(known.outer, name, functions))
            }
            Outer::State(id) => {
                let states = std::iter::successors(Some(id), |&id| self.state(id).parent);
                states
                    .map(|id| self.state(id))
                    .find_map(|state| func(&state.funcs))
                    .or_else(|| self.member(Outer::Class(self.state(id).outer), name, functions))
            }
            Outer::Struct(id) => {
                let structs = std::iter::successors(Some(id), |&id| self.structure(id).parent);
                structs
                    .map(|id| self.structure(id))
                    .find_map(|structure| var(&structure.vars))
                    .or_else(|| self.member(self.structure(id).outer, name, functions))
            }
            Outer::Class(id) => self.parents(id).map(|id| self.class(id)).find_map(|class| {
                let state = |&&id: &&StateId| self.state(id).name.eq_ignore_ascii_case(name);
                func(&class.funcs)
                    .or_else(|| var(&class.vars))
                    .or_else(|| var(&class.own))
                    .or_else(|| {
                        let found = class.states.iter().find(state).filter(|_| !functions);
                        found.map(|&id| Symbol::State(id))
                    })
            }),
        }
    }

    /// Finds a function by name in a class, or in what it extends.
    pub fn find_func(&self, class: ClassId, name: &str) -> Option<FuncId> {
        match self.member(Outer::Class(class), name, true) {
            Some(Symbol::Func(func)) => Some(func),
            _ => None,
        }
    }

    pub fn find_state(&self, class: ClassId, name: &str) -> Option<StateId> {
        self.parents(class).find_map(|id| {
            let states = &self.class(id).states;
            states
                .iter()
                .copied()
                .find(|&id| self.state(id).name.eq_ignore_ascii_case(name))
        })
    }

    pub fn kind(&self, of: &Type) -> Kind {
        match of {
            Type::Int => Kind::Int,
            Type::Float => Kind::Float,
            Type::Bool => Kind::Bool,
            Type::Byte | Type::Mask4 | Type::Enum(_) => Kind::Byte,
            Type::Name => Kind::Name,
            Type::Str => Kind::Text,
            Type::StringRef => Kind::StringRef,
            Type::Vector => Kind::Vector,
            Type::Rotator => Kind::Rotator,
            Type::Class(id) if self.class(*id).interface => Kind::Interface,
            Type::Class(_) | Type::ClassOf(_) => Kind::Object,
            Type::Struct(id) => match &*self.structure(*id).name {
                "Vector" => Kind::Vector,
                "Rotator" => Kind::Rotator,
                _ => Kind::Struct,
            },
            Type::Delegate(..) => Kind::Delegate,
            Type::Array(_) | Type::Fixed(..) => Kind::None,
        }
    }

    pub fn type_name(&self, of: &Type) -> String {
        match of {
            Type::Int => "int".into(),
            Type::Float => "float".into(),
            Type::Bool => "bool".into(),
            Type::Byte => "byte".into(),
            Type::Mask4 => "biomask4".into(),
            Type::Name => "name".into(),
            Type::Str => "string".into(),
            Type::StringRef => "stringref".into(),
            Type::Vector => "Vector".into(),
            Type::Rotator => "Rotator".into(),
            Type::Class(id) => self.class(*id).name.clone(),
            Type::ClassOf(id) => format!("class<{}>", self.class(*id).name),
            Type::Struct(id) => self.structure(*id).name.clone(),
            Type::Enum(id) => self.enumeration(*id).name.clone(),
            Type::Delegate(id, _) => format!("delegate<{}>", self.func(*id).name),
            Type::Array(inner) => format!("array<{}>", self.type_name(inner)),
            Type::Fixed(inner, count) => format!("{}[{count}]", self.type_name(inner)),
        }
    }

    /// The name the compiler Mod Manager uses goes by when it compares two
    /// types: that of what a list holds, and of what a delegate runs.
    pub fn bare_name(&self, of: &Type) -> String {
        match of {
            Type::ClassOf(_) => "Class".into(),
            Type::Array(inner) | Type::Fixed(inner, _) => self.bare_name(inner),
            Type::Delegate(id, _) => self.func(*id).name.clone(),
            other => self.type_name(other),
        }
    }

    pub fn shown(&self, of: Option<&Type>) -> String {
        of.map_or_else(|| "None".into(), |of| self.type_name(of))
    }

    pub fn property_class(&self, of: &Type) -> &'static str {
        match of {
            Type::Int => "IntProperty",
            Type::Float => "FloatProperty",
            Type::Bool => "BoolProperty",
            Type::Byte | Type::Enum(_) => "ByteProperty",
            Type::Mask4 => "BioMask4Property",
            Type::Name => "NameProperty",
            Type::Str => "StrProperty",
            Type::StringRef => "StringRefProperty",
            Type::Class(id) if self.is_component(*id) => "ComponentProperty",
            Type::Class(id) if self.class(*id).interface => "InterfaceProperty",
            Type::Class(_) => "ObjectProperty",
            Type::ClassOf(_) => "ClassProperty",
            Type::Struct(_) | Type::Vector | Type::Rotator => "StructProperty",
            Type::Delegate(..) => "DelegateProperty",
            Type::Array(_) => "ArrayProperty",
            Type::Fixed(inner, _) => self.property_class(inner),
        }
    }

    /// How many bytes a value takes in the game's memory.
    pub fn size(&self, of: &Type) -> usize {
        match of {
            Type::Fixed(inner, count) => self.size(inner) * *count as usize,
            Type::Struct(id) => self.layout(*id).0,
            Type::Array(_) => 0,
            other => match self.kind(other) {
                Kind::Byte => 1,
                Kind::Int | Kind::Bool | Kind::Float | Kind::StringRef => 4,
                Kind::Object | Kind::Name => 8,
                Kind::Delegate | Kind::Interface => 16,
                Kind::Vector | Kind::Rotator => 12,
                Kind::None | Kind::Struct | Kind::Text => 0,
            },
        }
    }

    fn layout(&self, id: StructId) -> (usize, usize) {
        let (mut size, mut align) = (0_usize, 4);
        let mut last_bool = false;
        let mut bits = 0;
        for var in self.structure(id).vars.iter().map(|&id| self.var(id)) {
            let (of, count) = match &var.of {
                Type::Fixed(inner, count) => (&**inner, *count as usize),
                other => (other, 1),
            };
            let kind = self.kind(of);
            let mut is_bool = kind == Kind::Bool;
            let (bytes, to) = match of {
                Type::Array(_) => (16, 8),
                Type::Struct(id) => {
                    let (bytes, to) = self.layout(*id);
                    (bytes * count, to)
                }
                _ if kind == Kind::Text => (16 * count, 8),
                _ if kind == Kind::Byte => (count, 1),
                _ if matches!(kind, Kind::Object | Kind::Delegate) => (self.size(of) * count, 8),
                _ if is_bool && last_bool => {
                    bits += 1;
                    is_bool = bits <= 32;
                    (0, 4)
                }
                _ => {
                    bits = 0;
                    (self.size(of) * count, 4)
                }
            };
            size = size.next_multiple_of(to) + bytes;
            align = align.max(to);
            last_bool = is_bool;
        }
        (size.next_multiple_of(align), align)
    }

    /// Whether the result of a function must be freed.
    pub fn frees_result(&self, func: &Func) -> bool {
        func.result.is_some_and(|id| {
            let var = self.var(id);
            var.flags & NEEDS_CONSTRUCTOR != 0 || self.size(&var.of) > 64
        })
    }

    pub fn result(&self, func: FuncId) -> Option<&Type> {
        self.func(func).result.map(|id| &self.var(id).of)
    }

    /// Whether two functions take and give the same.
    pub fn same_signature(&self, a: FuncId, b: FuncId) -> bool {
        if a == b {
            return true;
        }
        let (x, y) = (self.func(a), self.func(b));
        let results = match (self.result(a), self.result(b)) {
            (None, None) => true,
            (Some(a), Some(b)) => a.is(b),
            _ => false,
        };
        results
            && x.parameters.len() == y.parameters.len()
            && x.parameters
                .iter()
                .zip(&y.parameters)
                .all(|(&a, &b)| self.type_equal(Some(&self.var(a).of), Some(&self.var(b).of)))
    }

    /// Whether a value of one type can stand for the other with no cast.
    pub fn type_equal(&self, a: Option<&Type>, b: Option<&Type>) -> bool {
        let (Some(x), Some(y)) = (a, b) else {
            let some = a.or(b);
            return some.is_none_or(|t| {
                matches!(t, Type::Class(_) | Type::ClassOf(_) | Type::Delegate(..))
            });
        };
        match (x, y) {
            (Type::Delegate(a, _), Type::Delegate(b, _)) => self.same_signature(*a, *b),
            (Type::Array(a), Type::Array(b)) => self.type_equal(Some(a), Some(b)),
            (Type::ClassOf(a), Type::ClassOf(b)) => a == b,
            (Type::Fixed(a, n), Type::Fixed(b, m)) => n == m && self.type_equal(Some(a), Some(b)),
            (Type::Enum(_), Type::Byte) | (Type::Byte, Type::Enum(_)) => true,
            _ => {
                let kinds = (self.kind(x), self.kind(y));
                x.is(y)
                    || matches!(
                        kinds,
                        (Kind::Vector, Kind::Vector) | (Kind::Rotator, Kind::Rotator)
                    )
            }
        }
    }

    pub fn add_operator(&mut self, id: FuncId) {
        let func = self.func(id);
        let Some(friendly) = func.friendly.clone() else {
            return;
        };
        let place = match func.parameters.len() {
            1 if func.flags & PREFIX != 0 => BEFORE,
            1 => AFTER,
            2 => BETWEEN,
            _ => return,
        };
        let op = OpId(self.operators.len() as u32);
        self.operators.push(Operator { func: id });
        self.fixes[place]
            .entry(key(&friendly))
            .or_default()
            .push(op);
        self.words.insert(friendly);
    }

    pub fn remove_operator(&mut self, id: FuncId) {
        for table in &mut self.fixes {
            for list in table.values_mut() {
                list.retain(|op| self.operators[op.0 as usize].func != id);
            }
        }
    }

    pub fn operators(&self, place: usize, written: &str) -> &[OpId] {
        self.fixes[place]
            .get(&key(written))
            .map_or(&[], Vec::as_slice)
    }

    /// Whether a word is an operator between two values.
    pub fn is_word_operator(&self, word: &str) -> bool {
        ["Dot", "Cross", "ClockwiseFrom"]
            .iter()
            .any(|w| w.eq_ignore_ascii_case(word))
            || self.words.contains(word)
    }
}

impl Type {
    /// Whether they are the very same. Lists, delegates and kinds of class
    /// never are: the compiler Mod Manager uses tells them apart.
    pub fn is(&self, other: &Type) -> bool {
        self == other
            && !matches!(
                self,
                Type::Array(_) | Type::Fixed(..) | Type::Delegate(..) | Type::ClassOf(_)
            )
    }
}

fn key(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// How a script writes the operator a function's name spells out.
pub fn operator_sign(verbose: &str) -> Option<&'static str> {
    Some(match verbose {
        "AddEqual" => "+=",
        "SubtractEqual" => "-=",
        "MultiplyEqual" => "*=",
        "DivideEqual" => "/=",
        "EqualEqual" => "==",
        "NotEqual" => "!=",
        "ComplementEqual" => "~=",
        "Less" => "<",
        "LessEqual" => "<=",
        "Greater" => ">",
        "GreaterEqual" => ">=",
        "AddAdd" => "++",
        "SubtractSubtract" => "--",
        "Subtract" => "-",
        "Add" => "+",
        "Multiply" => "*",
        "Divide" => "/",
        "MultiplyMultiply" => "**",
        "Percent" => "%",
        "AndAnd" => "&&",
        "OrOr" => "||",
        "XorXor" => "^^",
        "Concat" => "$",
        "ConcatEqual" => "$=",
        "At" => "@",
        "AtEqual" => "@=",
        "Complement" => "~",
        "And" => "&",
        "Or" => "|",
        "Xor" => "^",
        "GreaterGreater" => ">>",
        "LessLess" => "<<",
        "Not" => "!",
        "GreaterGreaterGreater" => ">>>",
        "Dot" => "Dot",
        "Cross" => "Cross",
        "ClockwiseFrom" => "ClockwiseFrom",
        _ => return None,
    })
}

/// How tight an operator binds when nothing says it.
pub fn default_precedence(sign: &str) -> u8 {
    match sign {
        "+=" | "-=" | "*=" | "/=" => 34,
        "==" | "~=" | "<" | "<=" | ">" | ">=" | "ClockwiseFrom" => 24,
        "!=" => 26,
        "*" | "/" | "Dot" | "Cross" => 16,
        "**" => 12,
        "%" => 18,
        "&&" | "^^" => 30,
        "||" => 32,
        "$" | "@" => 40,
        "$=" | "@=" => 44,
        "&" | "|" | "^" => 28,
        ">>" | "<<" | ">>>" => 22,
        _ => 20,
    }
}

/// What a field of a class says first: its base, and the field after it.
pub fn field<'a>(package: &Package, index: i32, data: &'a [u8]) -> Result<(i32, i32, Reader<'a>)> {
    let mut r = Reader::new(data, props::end(package, index, data)?);
    let base = r.i32()?;
    let next = r.i32()?;
    Ok((base, next, r))
}

/// A property as a package holds it.
pub struct RawVar {
    pub next: i32,
    pub count: i32,
    pub flags: u64,
    pub category: String,
    pub of: TypeName,
    pub inner_flags: u64,
}

pub fn raw_var(package: &Package, index: i32) -> Result<RawVar> {
    let data = package.data(index)?;
    let (_, next, mut r) = field(package, index, &data)?;
    let count = r.i32()?;
    let flags = r.u64()?;
    let category = package.name([r.i32()?, r.i32()?]).to_string();
    r.i32()?;
    if flags & NET != 0 {
        r.u16()?;
    }
    let named = |index: i32| package.object_name(index).to_string();
    let word = |word: &str| TypeName::Word(word.into());
    let mut inner_flags = 0;
    let of = match package.class_name(index) {
        "IntProperty" => word("int"),
        "FloatProperty" => word("float"),
        "BoolProperty" => word("bool"),
        "NameProperty" => word("name"),
        "StrProperty" => word("string"),
        "StringRefProperty" => word("stringref"),
        "BioMask4Property" => word("biomask4"),
        "ByteProperty" => match r.i32()? {
            0 => word("byte"),
            index => TypeName::Word(named(index)),
        },
        "ClassProperty" => {
            r.i32()?;
            TypeName::ClassOf(named(r.i32()?))
        }
        "ArrayProperty" => {
            let inner = raw_var(package, r.i32()?)?;
            inner_flags = inner.flags;
            TypeName::Array(Box::new(inner.of))
        }
        "DelegateProperty" => {
            let func = r.i32()?;
            let outer = package.outer(func);
            let mut class = package.outer(index);
            while class != 0 && package.class_name(class) != "Class" {
                class = package.outer(class);
            }
            // A function of the class itself, or of one it extends, goes by
            // its name alone.
            while class != 0 && class != outer {
                class = package.export(class).map_or(0, |e| e.superclass);
            }
            let name = package.object_name(func).text.to_string();
            TypeName::Delegate(if class != 0 && class == outer {
                name
            } else {
                format!("{}.{name}", named(outer))
            })
        }
        "StructProperty" | "ObjectProperty" | "ComponentProperty" | "InterfaceProperty" => {
            TypeName::Word(named(r.i32()?))
        }
        // The engine alone uses a map.
        _ => word("Object"),
    };
    Ok(RawVar {
        next,
        count,
        flags,
        category,
        of,
        inner_flags,
    })
}

/// Reads the classes of packages into a library, in two steps: every name
/// first, then what each points at.
impl Library {
    /// Adds the classes of `package`. `replaced`: a class to leave out.
    pub fn load(&mut self, package: &Package, replaced: Option<&str>) -> Result {
        self.third = package.game == Game::Le3;
        let mut classes = Vec::new();
        for (i, export) in package.exports.iter().enumerate() {
            if export.class != 0 || export.is_default() {
                continue;
            }
            let index = i as i32 + 1;
            let name = package.object_name(index).to_string();
            if replaced.is_some_and(|replaced| replaced.eq_ignore_ascii_case(&name)) {
                continue;
            }
            let data = ClassData::read(package, index)
                .map_err(|error| format!("the class {name} in {}: {error}", package.file))?;
            // Of a class of another package, only a part may be here.
            if data.defaults <= 0 {
                continue;
            }
            let path = if !package.is_forced(index) {
                format!("{}.{}", package.file, package.path(index))
            } else {
                package.path(index)
            };
            let class = Class {
                name: name.clone(),
                path,
                flags: data.flags,
                config: package.name(data.config).to_string(),
                ..Class::default()
            };
            let Some(id) = self.add_class(class) else {
                continue;
            };
            self.follow(&name, id);
            classes.push((id, index, data));
            if name == "Object" {
                self.intrinsics(package.game, id);
            }
        }
        for (id, index, data) in &classes {
            self.link(package, *id, *index, data).map_err(|error| {
                format!("{} in {}: {error}", package.path(*index), package.file)
            })?;
        }
        let mut bodies = Vec::new();
        for (id, index, data) in &classes {
            self.declare(package, *id, *index, data, &mut bodies)
                .map_err(|error| {
                    format!("{} in {}: {error}", package.path(*index), package.file)
                })?;
        }
        for (id, _, _) in &classes {
            self.classes[id.0 as usize].interface = self.is_named(*id, "Interface");
            self.add_own(*id);
        }
        for &(index, id) in &bodies {
            self.fill_struct(package, id, index)?;
        }
        for &(index, id) in &bodies {
            let raw = super::objects::StructData::read(package, index)?;
            self.read_defaults(package, id, &raw.defaults)
                .map_err(|error| format!("{} in {}: {error}", package.path(index), package.file))?;
        }
        for (id, index, data) in &classes {
            self.fill(package, *id, data).map_err(|error| {
                format!("{} in {}: {error}", package.path(*index), package.file)
            })?;
        }
        if package.file == "Engine" {
            self.engine_vars();
        }
        Ok(())
    }

    /// The classes the engine makes itself once it has another.
    fn follow(&mut self, name: &str, id: ClassId) {
        let mut add = |name: &str, parent: ClassId| {
            let class = Class {
                name: name.into(),
                path: format!("Engine.{name}"),
                parent: Some(parent),
                ..Class::default()
            };
            self.add_class(class)
        };
        match name {
            "Player" => {
                if let Some(connection) = add("NetConnection", id) {
                    add("ChildConnection", connection);
                }
            }
            "Texture2D" => drop(add("LightMapTexture2D", id)),
            "CodecMovie" => drop(add("CodecMovieBink", id)),
            _ => {}
        }
    }

    /// The classes no package holds, which the engine makes itself.
    fn intrinsics(&mut self, _game: Game, root: ClassId) {
        let float = |text| Expr::new(Node::Float(text), 0, 0);
        self.add_const(Const {
            name: "NaN".into(),
            value: float(f32::from_bits(u32::MAX)),
        });
        self.add_const(Const {
            name: "Infinity".into(),
            value: float(f32::INFINITY),
        });
        let properties = [
            "ByteProperty",
            "IntProperty",
            "BoolProperty",
            "FloatProperty",
            "ObjectProperty",
            "ComponentProperty",
            "ClassProperty",
            "InterfaceProperty",
            "NameProperty",
            "StrProperty",
            "ArrayProperty",
            "MapProperty",
            "StructProperty",
            "DelegateProperty",
            "StringRefProperty",
        ];
        let core = [
            ("Package", "Object"),
            ("Field", "Object"),
            ("Struct", "Field"),
            ("State", "Struct"),
            ("Class", "State"),
            ("ScriptStruct", "Struct"),
            ("Function", "Struct"),
            ("Enum", "Field"),
            ("Const", "Field"),
            ("Property", "Field"),
        ];
        let engine = [
            ("Client", "Object"),
            ("StaticMesh", "Object"),
            ("FracturedStaticMesh", "StaticMesh"),
            ("ShadowMap1D", "Object"),
            ("LevelBase", "Object"),
            ("Level", "LevelBase"),
            ("PendingLevel", "LevelBase"),
            ("Model", "Object"),
            ("World", "Object"),
            ("Polys", "Object"),
            ("ShaderCache", "Object"),
        ];
        let core = core
            .into_iter()
            .chain(properties.map(|name| (name, "Property")));
        let all = core.map(|(name, parent)| ("Core", name, parent));
        let all = all.chain(engine.map(|(name, parent)| ("Engine", name, parent)));
        for (package, name, parent) in all {
            let class = Class {
                name: name.into(),
                path: format!("{package}.{name}"),
                parent: self.find_class(parent).or(Some(root)),
                flags: 0x1000_0000,
                ..Class::default()
            };
            self.add_class(class);
        }
        let basic = [
            (
                "Client",
                Type::Int,
                &["StartupResolutionX", "StartupResolutionY"][..],
            ),
            (
                "Client",
                Type::Bool,
                &["StartupFullscreen", "UseHardwareCursor"],
            ),
            (
                "StaticMesh",
                Type::Bool,
                &[
                    "UseSimpleRigidBodyCollision",
                    "UseSimpleLineCollision",
                    "UseSimpleBoxCollision",
                    "bUsedForInstancing",
                    "ForceDoubleSidedShadowVolumes",
                    "UseFullPrecisionUVs",
                ],
            ),
            (
                "StaticMesh",
                Type::Float,
                &["LODDistanceRatio", "LODMaxRange"],
            ),
            (
                "StaticMesh",
                Type::Int,
                &["LightMapCoordinateIndex", "LightMapResolution"],
            ),
            (
                "Level",
                Type::Float,
                &["LightmapTotalSize", "ShadowmapTotalSize"],
            ),
            (
                "FracturedStaticMesh",
                Type::Bool,
                &[
                    "bSliceUsingCoreCollision",
                    "bUniformFragmentHealth",
                    "bCompositeChunksExplodeOnImpact",
                    "bFixIsolatedChunks",
                    "bAlwaysBreakOffIsolatedIslands",
                    "bSpawnPhysicsChunks",
                ],
            ),
            (
                "FracturedStaticMesh",
                Type::Float,
                &[
                    "CoreMeshScale",
                    "FragmentDestroyEffectScale",
                    "FragmentHealthScale",
                    "FragmentMinHealth",
                    "FragmentMaxHealth",
                    "ChunkLinVel",
                    "ChunkAngVel",
                    "ChunkLinHorizontalScale",
                    "ExplosionVelScale",
                    "ChanceOfPhysicsChunk",
                    "ExplosionChanceOfPhysicsChunk",
                    "NormalPhysicsChunkScaleMin",
                    "NormalPhysicsChunkScaleMax",
                    "ExplosionPhysicsChunkScaleMin",
                    "ExplosionPhysicsChunkScaleMax",
                    "MinConnectionSupportArea",
                ],
            ),
            ("FracturedStaticMesh", Type::Int, &["OutsideMaterialIndex"]),
        ];
        for (class, of, names) in basic {
            self.engine_var(class, names, &of);
        }
    }

    fn engine_var(&mut self, class: &str, names: &[&str], of: &Type) {
        let Some(class) = self.find_class(class) else {
            return;
        };
        for &name in names {
            let var = self.add_var(Var {
                name: name.into(),
                of: of.clone(),
                flags: 0,
                inner_flags: 0,
                category: "None".into(),
                outer: Outer::Class(class),
            });
            self.classes[class.0 as usize].vars.push(var);
        }
    }

    /// The variables of the engine's own classes whose types come with its
    /// package.
    fn engine_vars(&mut self) {
        let list = |of: Type| Type::Array(Rc::new(of));
        let vars = [
            ("StaticMesh", "BodySetup", "RB_BodySetup", false),
            ("ChildConnection", "Parent", "NetConnection", false),
            ("NetConnection", "Children", "ChildConnection", true),
            (
                "FracturedStaticMesh",
                "SourceStaticMesh",
                "StaticMesh",
                false,
            ),
            ("FracturedStaticMesh", "SourceCoreMesh", "StaticMesh", false),
            ("FracturedStaticMesh", "CoreMeshScale3D", "Vector", false),
            ("FracturedStaticMesh", "CoreMeshOffset", "Vector", false),
            ("FracturedStaticMesh", "CoreMeshRotation", "Rotator", false),
            ("FracturedStaticMesh", "PlaneBias", "Vector", false),
            (
                "FracturedStaticMesh",
                "FragmentDestroyEffect",
                "ParticleSystem",
                false,
            ),
            (
                "FracturedStaticMesh",
                "FragmentDestroyEffects",
                "ParticleSystem",
                true,
            ),
            (
                "FracturedStaticMesh",
                "DynamicOutsideMaterial",
                "MaterialInterface",
                false,
            ),
            (
                "FracturedStaticMesh",
                "LoseChunkOutsideMaterial",
                "MaterialInterface",
                false,
            ),
            ("Material", "ReferencedTextureGuids", "Guid", true),
            ("Material", "EditorComments", "string", true),
            (
                "MaterialExpression",
                "MaterialExpressionEditorX",
                "int",
                false,
            ),
            (
                "MaterialExpression",
                "MaterialExpressionEditorY",
                "int",
                false,
            ),
        ];
        for (class, name, of, many) in vars {
            let known = self.find_class(class).map(Outer::Class);
            let taken = known.is_none_or(|class| self.member(class, name, false).is_some());
            if let Some(of) = self.find_type(of).filter(|_| !taken) {
                self.engine_var(class, &[name], &if many { list(of) } else { of });
            }
        }
    }

    /// Finds the classes a class points at.
    fn link(&mut self, package: &Package, id: ClassId, index: i32, data: &ClassData) -> Result {
        let find = |this: &Self, index: i32| {
            let name = package.object_name(index).to_string();
            this.find_class(&name)
                .ok_or_else(|| format!("no class {name} is known"))
        };
        let export = package.export(index).ok_or("no such export")?;
        let parent = match export.superclass {
            0 => None,
            index => Some(find(self, index)?),
        };
        let within = if data.within == 0 {
            None
        } else {
            Some(find(self, data.within)?)
        };
        let interfaces = data.interfaces.iter().map(|&(class, _)| find(self, class));
        let interfaces = interfaces.collect::<Result<Vec<_>>>()?;
        let class = &mut self.classes[id.0 as usize];
        class.parent = parent;
        class.within = within;
        class.interfaces = interfaces;
        class.table = data
            .table
            .iter()
            .map(|&i| package.object_name(i).to_string())
            .collect();
        Ok(())
    }

    /// Declares what a class holds, by name.
    fn declare(
        &mut self,
        package: &Package,
        id: ClassId,
        _index: i32,
        data: &ClassData,
        bodies: &mut Vec<(i32, StructId)>,
    ) -> Result {
        let slot = id.0 as usize;
        let outer = Outer::Class(id);
        let mut next = data.state.body.children;
        while next > 0 {
            let index = next;
            let raw = package.data(index)?;
            let (_, after, mut r) = field(package, index, &raw)?;
            next = after;
            let name = package.object_name(index).to_string();
            match package.class_name(index) {
                "Const" => {
                    let value = super::outline::constant(&r.string()?)
                        .map_err(|error| format!("the constant {name}: {error}"))?;
                    let added = self.add_const(Const { name, value });
                    self.classes[slot].consts.push(added);
                }
                "Enum" => {
                    let added = self.read_enum(package, name, outer, &mut r)?;
                    self.classes[slot].enums.push(added);
                }
                "ScriptStruct" => {
                    let added = self.read_struct(package, index, name, outer, bodies)?;
                    self.classes[slot].structs.push(added);
                }
                "State" => {
                    let state = super::objects::StateData::read(package, index)?;
                    let added = StateId(self.states.len() as u32);
                    self.states.push(State {
                        name,
                        parent: None,
                        flags: state.flags,
                        ignores: state.ignores,
                        funcs: Vec::new(),
                        outer: id,
                    });
                    for &(_, func) in &state.funcs {
                        let func = self.read_func(package, func, Outer::State(added))?;
                        self.states[added.0 as usize].funcs.push(func);
                    }
                    self.classes[slot].states.push(added);
                }
                _ => {}
            }
        }
        for &(_, func) in data.state.funcs.iter().filter(|(_, func)| *func > 0) {
            let func = self.read_func(package, func, outer)?;
            self.classes[slot].funcs.push(func);
        }
        Ok(())
    }

    fn read_enum(
        &mut self,
        package: &Package,
        name: String,
        outer: Outer,
        r: &mut Reader<'_>,
    ) -> Result<EnumId> {
        let count = r.count()?;
        let values = (0..count).map(|_| Ok(package.name([r.i32()?, r.i32()?]).to_string()));
        let mut values = values.collect::<Result<Vec<_>>>()?;
        // The last one counts the others.
        values.pop();
        Ok(self.add_enum(Enum {
            name,
            values,
            outer,
        }))
    }

    fn read_struct(
        &mut self,
        package: &Package,
        index: i32,
        name: String,
        outer: Outer,
        bodies: &mut Vec<(i32, StructId)>,
    ) -> Result<StructId> {
        let raw = super::objects::StructData::read(package, index)?;
        let id = self.add_struct(
            Struct {
                name,
                parent: None,
                flags: raw.flags,
                vars: Vec::new(),
                structs: Vec::new(),
                outer,
                defaults: Rc::default(),
                starts_set: false,
            },
            true,
        );
        bodies.push((index, id));
        let mut next = raw.body.children;
        while next > 0 {
            let index = next;
            let data = package.data(index)?;
            next = field(package, index, &data)?.1;
            if package.class_name(index) == "ScriptStruct" {
                let name = package.object_name(index).to_string();
                let inner = self.read_struct(package, index, name, Outer::Struct(id), bodies)?;
                self.structs[id.0 as usize].structs.push(inner);
            }
        }
        Ok(id)
    }

    /// Reads a struct's variables, its base and what they start with.
    fn fill_struct(&mut self, package: &Package, id: StructId, index: i32) -> Result {
        let raw = super::objects::StructData::read(package, index)?;
        if raw.body.base != 0 {
            let name = package.object_name(raw.body.base).to_string();
            let outer = self.structure(id).outer;
            let near = match self.resolve(&TypeName::Word(name.clone()), outer)? {
                Type::Struct(base) => base,
                _ => return Err(format!("{name} is no struct")),
            };
            self.structs[id.0 as usize].parent = Some(near);
        }
        let mut next = raw.body.children;
        while next > 0 {
            let index = next;
            if package.class_name(index).ends_with("Property") {
                let (var, after) = self.read_var(package, index, Outer::Struct(id))?;
                self.structs[id.0 as usize].vars.push(var);
                next = after;
            } else {
                next = field(package, index, &package.data(index)?)?.1;
            }
        }
        Ok(())
    }

    pub fn read_var(
        &mut self,
        package: &Package,
        index: i32,
        outer: Outer,
    ) -> Result<(VarId, i32)> {
        let raw = raw_var(package, index)?;
        let name = package.object_name(index).to_string();
        // An unknown type only hurts a script that uses it.
        let of = self
            .resolve(&raw.of, outer)
            .or_else(|error| self.find_type("Object").ok_or(error))?;
        let of = if raw.count > 1 {
            Type::Fixed(Rc::new(of), raw.count)
        } else {
            of
        };
        let var = Var {
            name,
            of,
            flags: raw.flags,
            inner_flags: raw.inner_flags,
            category: raw.category,
            outer,
        };
        Ok((self.add_var(var), raw.next))
    }

    fn read_func(&mut self, package: &Package, index: i32, outer: Outer) -> Result<FuncId> {
        let data = super::objects::FuncData::read(package, index)?;
        let name = package.object_name(index).to_string();
        let (precedence, friendly) = if package.game == Game::Le3 {
            operator_of(&name, data.flags)
        } else {
            let friendly = package.name(data.friendly).text.to_string();
            (
                data.precedence,
                (data.flags & OPERATOR != 0).then_some(friendly),
            )
        };
        let func = Func {
            name,
            flags: data.flags,
            native: data.native,
            precedence,
            friendly,
            result: None,
            parameters: Vec::new(),
            locals: Vec::new(),
            outer,
            up: None,
        };
        Ok(self.add_func(func))
    }

    /// Reads a class's variables, and what its functions take and give.
    fn fill(&mut self, package: &Package, id: ClassId, data: &ClassData) -> Result {
        let slot = id.0 as usize;
        let mut next = data.state.body.children;
        let mut states = self.class(id).states.clone().into_iter();
        while next > 0 {
            let index = next;
            let class = package.class_name(index);
            if class.ends_with("Property") {
                let (var, after) = self.read_var(package, index, Outer::Class(id))?;
                self.classes[slot].vars.push(var);
                next = after;
                continue;
            }
            next = field(package, index, &package.data(index)?)?.1;
            if class == "State" {
                let state = states.next().ok_or("a state is lost")?;
                let raw = super::objects::StateData::read(package, index)?;
                for (func, &(_, index)) in
                    self.state(state).funcs.clone().into_iter().zip(&raw.funcs)
                {
                    self.fill_func(package, func, index)?;
                }
                self.link_state(
                    id,
                    state,
                    package.export(index).map_or(0, |e| e.superclass),
                    package,
                )?;
            }
        }
        let funcs = data.state.funcs.iter().filter(|(_, func)| *func > 0);
        for (func, &(_, index)) in self.class(id).funcs.clone().into_iter().zip(funcs) {
            self.fill_func(package, func, index)?;
        }
        Ok(())
    }

    /// The state a state extends: the one it names, else the one of its name
    /// in the class above.
    fn link_state(
        &mut self,
        class: ClassId,
        state: StateId,
        base: i32,
        package: &Package,
    ) -> Result {
        let name = package.object_name(base).to_string();
        let own = self.state(state).name.clone();
        let parent = if base != 0 && !name.eq_ignore_ascii_case(&own) {
            self.find_state(class, &name)
        } else {
            self.class(class)
                .parent
                .and_then(|parent| self.find_state(parent, &own))
        };
        self.states[state.0 as usize].parent = parent.filter(|&parent| parent != state);
        Ok(())
    }

    fn fill_func(&mut self, package: &Package, id: FuncId, index: i32) -> Result {
        let mut next = super::objects::FuncData::read(package, index)?
            .body
            .children;
        let slot = id.0 as usize;
        while next > 0 && package.class_name(next).ends_with("Property") {
            let (var, after) = self.read_var(package, next, Outer::Func(id))?;
            next = after;
            let flags = self.var(var).flags;
            let func = &mut self.funcs[slot];
            if flags & RETURN != 0 {
                func.result = Some(var);
            } else if flags & PARAMETER != 0 {
                func.parameters.push(var);
            } else {
                func.locals.push(var);
            }
        }
        if self.func(id).flags & OPERATOR != 0 {
            self.add_operator(id);
        }
        Ok(())
    }
}

/// How tight an operator of the third game binds and how it is written: its
/// function's name says both, `Add_FloatFloat_20` for one.
fn operator_of(name: &str, flags: u32) -> (u8, Option<String>) {
    if flags & OPERATOR == 0 {
        return (0, None);
    }
    let parts: Vec<&str> = name.split('_').collect();
    let mut precedence = match parts[..] {
        [_, _, precedence] => precedence.parse().unwrap_or(0),
        _ => 0,
    };
    let Some(sign) = operator_sign(parts[0]) else {
        return (precedence, (parts.len() > 1).then(|| parts[0].to_owned()));
    };
    if precedence == 0 {
        precedence = if name == "SubtractEqual_StrStr" {
            45
        } else {
            default_precedence(sign)
        };
    }
    (precedence, Some(sign.to_owned()))
}
