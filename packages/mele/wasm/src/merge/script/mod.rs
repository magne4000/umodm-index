//! Compiles UnrealScript into the game's packages: a function, a member of a
//! class, or a class. It follows the compiler of Legendary Explorer Core,
//! which Mod Manager uses, down to the code it writes.

mod body;
mod defaults;
mod emit;
mod lex;
mod library;
mod objects;
mod outline;
mod tree;
mod values;

use std::collections::HashMap;
use std::rc::Rc;

use super::package::{EXPORT_FORCED, FLAG_PUBLIC, FLAGS_LOADED, Game, Name, Package, Reader, put};
use super::props::What;
use super::types::Types;
use body::{Body, Code};
use defaults::Defaults;
use emit::{Emitter, Finder, Script};
use lex::Source;
use library::{Class, Enum, Func, Library, State, Struct, Var, flags::*};
use objects::{ClassData, FuncData, StateData, StructData, entry, new_export, new_head, set_next};
use outline::{
    ClassDecl, EnumDecl, FuncDecl, Member, Outline, PROBES, Scope, StateDecl, StructDecl, VarDecl,
};
use tree::*;

pub use values::Set;

type Result<T = ()> = std::result::Result<T, String>;

const STANDALONE: u64 = 0x0008_0000_0000_0000;
const FLAG_NATIVE: u64 = 0x0400_0000_0000_0000;

/// What the packages hold, ready for a script that changes one of them.
pub struct Compiler {
    lib: Library,
    /// The functions of the classes that changed, each where it was before.
    pub moved: Vec<Moved>,
}

/// A place a function of the third game had in the table of its class.
pub struct Moved {
    class: String,
    name: String,
    place: usize,
}

/// A function read from a script, and what is known of it.
struct Read {
    id: FuncId,
    code: Option<Code>,
    defaults: Vec<(VarId, Option<Expr>)>,
    start: usize,
    end: usize,
}

struct ReadState {
    id: StateId,
    funcs: Vec<Read>,
    code: Code,
    start: usize,
}

/// What the packages loaded before another hold: they stay the same while it changes.
pub struct Below(Library);

impl Below {
    /// `packages`: those, in order.
    pub fn read(packages: &[Package]) -> Result<Self> {
        let mut lib = Library::default();
        for package in packages {
            lib.load(package, None)?;
        }
        Ok(Self(lib))
    }
}

impl Compiler {
    /// `below`: the packages loaded before `package`, in order.
    pub fn new(below: &[Package], package: &Package) -> Result<Self> {
        Self::over(&Below::read(below)?, package)
    }

    pub fn over(Below(below): &Below, package: &Package) -> Result<Self> {
        let mut lib = below.clone();
        lib.load(package, None)?;
        Ok(Self {
            lib,
            moved: Vec::new(),
        })
    }

    /// Replaces the code of the function `index`.
    pub fn function(&mut self, package: &mut Package, index: i32, text: &str) -> Result {
        let source = Source::read(text)?;
        let mut outline = Outline::new(&source);
        let Some(decl) = outline.func()? else {
            return Err("the script holds no function".into());
        };
        if decl.flags & FUNC_NATIVE != 0 {
            return Err("a function of the engine cannot change".into());
        }
        let holder = package.outer(index);
        let outer = self.holder(package, holder)?;
        let id = self.declare_func(&source, &decl, outer)?;
        self.put_func(outer, id);
        self.check_func(id, decl.start, &source)?;
        let read = self.read_func(&source, id, &decl)?;
        let mut find = Finder::new(&self.lib, package);
        write_func(&mut find, &source, &read, Some(index), holder)?;
        Ok(())
    }

    /// The class or the state an object of the package is.
    fn holder(&self, package: &Package, index: i32) -> Result<Outer> {
        let name = package.object_name(index).to_string();
        let missing = || format!("no class or state {} is known", package.path(index));
        if package.class_name(index) == "Class" {
            return Ok(Outer::Class(
                self.lib.find_class(&name).ok_or_else(missing)?,
            ));
        }
        let class = package.object_name(package.outer(index)).to_string();
        let class = self.lib.find_class(&class).ok_or_else(missing)?;
        let states = &self.lib.class(class).states;
        let state = states
            .iter()
            .find(|&&id| self.lib.state(id).name.eq_ignore_ascii_case(&name));
        Ok(Outer::State(*state.ok_or_else(missing)?))
    }

    /// Adds members to the class `index`, each in the place of the one of its
    /// name if any. `texts`: what each is, for an error, and its script.
    pub fn members<'t>(
        &mut self,
        package: &mut Package,
        below: &[Package],
        index: i32,
        texts: impl IntoIterator<Item = (&'t str, &'t str)>,
    ) -> Result {
        let Outer::Class(class) = self.holder(package, index)? else {
            return Err("only a class takes a member".into());
        };
        let data = ClassData::read(package, index)?;
        let mut members = Members::read(package, &data)?;
        for (name, text) in texts {
            self.member(package, below, (class, index), &mut members, text)
                .map_err(|error| format!("{name}: {error}"))?;
        }
        self.finish(package, class, index, data, members)
    }

    fn member(
        &mut self,
        package: &mut Package,
        below: &[Package],
        (class, index): (ClassId, i32),
        members: &mut Members,
        text: &str,
    ) -> Result {
        let source = Source::read(text)?;
        let decl = Outline::new(&source).member()?;
        let slot = class.0 as usize;
        match decl {
            Member::Var(decl) => {
                let id = self.declare_var(&source, &decl, Outer::Class(class))?;
                self.check_member_var(class, id, decl.start, &source)?;
                let known = members.find(package, |m| &mut m.vars, &decl.name);
                put_at(&mut self.lib.classes[slot].vars, known, id);
                let mut find = Finder::new(&self.lib, package);
                let old = known.map(|at| members.vars[at]);
                let new = write_var(&mut find, id, old, index)?;
                members.put(|m| &mut m.vars, known, new, old);
            }
            Member::Func(decl) => {
                let id = self.declare_func(&source, &decl, Outer::Class(class))?;
                self.put_func(Outer::Class(class), id);
                self.check_func(id, decl.start, &source)?;
                if package.game == Game::Le3 {
                    self.number(class);
                }
                let read = self.read_func(&source, id, &decl)?;
                let known = members.find(package, |m| &mut m.funcs, &decl.name);
                let mut find = Finder::new(&self.lib, package);
                let old = known.map(|at| members.funcs[at]);
                let new = write_func(&mut find, &source, &read, old, index)?;
                members.put(|m| &mut m.funcs, known, new, old);
            }
            Member::State(decl) => {
                let read = self.read_state(&source, &decl, class)?;
                let known = members.find(package, |m| &mut m.states, &decl.name);
                let mut find = Finder::new(&self.lib, package);
                let old = known.map(|at| members.states[at]);
                let new = write_state(&mut find, &source, &read, old, index)?;
                members.put(|m| &mut m.states, known, new, old);
            }
            Member::Struct(decl) => {
                let known = members.find(package, |m| &mut m.structs, &decl.name);
                let old = known.map(|at| members.structs[at]);
                let id = self.read_struct(
                    &source,
                    &decl,
                    Outer::Class(class),
                    old.is_some(),
                    package,
                    below,
                )?;
                let at = self.lib.class(class).structs.iter().position(|&known| {
                    self.lib
                        .structure(known)
                        .name
                        .eq_ignore_ascii_case(&decl.name)
                });
                put_at(&mut self.lib.classes[slot].structs, at, id);
                let mut find = Finder::new(&self.lib, package);
                let new = write_struct(&mut find, id, old, index)?;
                members.put(|m| &mut m.structs, known, new, old);
            }
            Member::Enum(decl) => {
                let known = members.find(package, |m| &mut m.enums, &decl.name);
                let id = self.declare_enum(&decl, Outer::Class(class));
                let at = self.lib.class(class).enums.iter().position(|&known| {
                    self.lib
                        .enumeration(known)
                        .name
                        .eq_ignore_ascii_case(&decl.name)
                });
                put_at(&mut self.lib.classes[slot].enums, at, id);
                let mut find = Finder::new(&self.lib, package);
                let old = known.map(|at| members.enums[at]);
                let new = write_enum(&mut find, id, old, index)?;
                members.put(|m| &mut m.enums, known, new, old);
            }
            Member::Class => {
                return Err("a script replaces members of a class, not the class".into());
            }
            Member::Const => return Err("a script adds no constant to a class".into()),
            Member::Defaults => {
                return Err("a script replaces no default property of a class".into());
            }
        }
        Ok(())
    }

    /// Adds the class a script holds below `outer`, or replaces it.
    pub fn class(
        &mut self,
        package: &mut Package,
        below: &[Package],
        outer: i32,
        existing: Option<i32>,
        name: &str,
        text: &str,
    ) -> Result<i32> {
        let source = Source::read(text)?;
        let decl = Outline::new(&source).class()?;
        if !decl.name.eq_ignore_ascii_case(name) {
            return Err(format!(
                "the script holds the class {}, not {name}",
                decl.name
            ));
        }
        let id = self.declare_class(package, outer, &decl)?;
        let slot = id.0 as usize;
        for (name, value) in &decl.consts {
            let value = outline::constant(value)?;
            let added = self.lib.add_const(library::Const {
                name: name.clone(),
                value,
            });
            self.lib.classes[slot].consts.push(added);
        }
        let outer_class = Outer::Class(id);
        for value in &decl.enums {
            let added = self.declare_enum(value, outer_class);
            self.lib.classes[slot].enums.push(added);
        }
        let mut structs = Vec::new();
        for decl in &decl.structs {
            let added = self.declare_struct(decl, outer_class);
            self.lib.classes[slot].structs.push(added);
            structs.push((added, decl));
        }
        for &(id, decl) in &structs {
            self.fill_struct(&source, id, decl)?;
        }
        for decl in &decl.vars {
            let added = self.declare_var(&source, decl, outer_class)?;
            self.check_member_var(id, added, decl.start, &source)?;
            self.lib.classes[slot].vars.push(added);
        }
        let mut funcs = Vec::new();
        for decl in &decl.funcs {
            let added = self.declare_func(&source, decl, outer_class)?;
            self.lib.classes[slot].funcs.push(added);
            funcs.push((added, decl));
        }
        for &(id, decl) in &funcs {
            self.check_func(id, decl.start, &source)?;
        }
        if package.game == Game::Le3 {
            self.number(id);
        }
        for &(id, decl) in &structs {
            self.struct_defaults(&source, id, decl, package, below)?;
        }
        let states = decl
            .states
            .iter()
            .map(|decl| self.declare_state(&source, decl, id));
        let states = states.collect::<Result<Vec<_>>>()?;
        let funcs = funcs
            .iter()
            .map(|&(id, decl)| self.read_func(&source, id, decl));
        let funcs = funcs.collect::<Result<Vec<_>>>()?;
        let states = states
            .into_iter()
            .zip(&decl.states)
            .map(|(id, decl)| self.fill_state(&source, id, decl));
        let states = states.collect::<Result<Vec<_>>>()?;
        let rules = match &decl.replication {
            Some(scope) => Body::new(&mut self.lib, &source, scope, outer_class)?.replication()?,
            None => Vec::new(),
        };

        let mut data = match existing {
            Some(index) => ClassData::read(package, index)?,
            None => ClassData::blank(package),
        };
        let index = match existing {
            Some(index) => index,
            None => {
                let index = new_export(package, 0, outer, &decl.name, Vec::new());
                package.exports[index as usize - 1].flags = FLAGS_LOADED | FLAG_PUBLIC | STANDALONE;
                index
            }
        };
        let old = Members::read(package, &data)?;
        let mut members = Members {
            changed: true,
            ..Members::default()
        };
        data.flags = self.lib.class(id).flags;
        if data.flags & CLASS_NATIVE != 0 {
            package.exports[index as usize - 1].flags |= FLAG_NATIVE;
        }
        if data.defaults == 0 {
            // The class must be there for its functions to be found in it.
            data.write(package, index);
            data.defaults = defaults::add_default(package, index);
        }
        let mut places = Vec::new();
        {
            let mut find = Finder::new(&self.lib, package);
            let class = self.lib.class(id);
            let config = Name::parse(&class.config);
            data.config = find.package.put_name(&config);
            data.library = [find.package.add_name("None"), 0];
            let base = class.parent.map_or(0, |parent| find.class(parent));
            data.state.body.base = base;
            find.package.exports[index as usize - 1].superclass = base;
            data.within = match self
                .lib
                .parents(id)
                .find_map(|id| self.lib.class(id).within)
            {
                Some(within) => find.class(within),
                None => 0,
            };
            if rules.is_empty() {
                data.state.body.script = Vec::new();
                data.state.body.memory = 0;
            } else {
                let emitter = Emitter::new(&mut find, &source, usize::MAX, id);
                let (script, found) = emitter.replication(&rules)?;
                data.state.body.memory = script.memory;
                data.state.body.script = script.bytes;
                places = found;
            }
            for &of in &class.structs {
                let known = old.named(find.package, &old.structs, &self.lib.structure(of).name);
                members
                    .structs
                    .push(write_struct(&mut find, of, known, index)?);
            }
            for &of in &class.enums {
                let known = old.named(find.package, &old.enums, &self.lib.enumeration(of).name);
                members.enums.push(write_enum(&mut find, of, known, index)?);
            }
            for &var in &class.vars {
                let name = &self.lib.var(var).name;
                let known = old.named(find.package, &old.vars, name);
                let new = write_var(&mut find, var, known, index)?;
                members.vars.push(new);
            }
            for read in &funcs {
                let name = &self.lib.func(read.id).name;
                let known = old.named(find.package, &old.funcs, name);
                members
                    .funcs
                    .push(write_func(&mut find, &source, read, known, index)?);
            }
            for read in &states {
                let name = &self.lib.state(read.id).name;
                let known = old.named(find.package, &old.states, name);
                members
                    .states
                    .push(write_state(&mut find, &source, read, known, index)?);
            }
            for (name, value) in &decl.consts {
                let known = old.named(find.package, &old.consts, name);
                members
                    .consts
                    .push(write_const(&mut find, name, value, known, index)?);
            }
            data.interfaces = Vec::new();
            for &interface in &class.interfaces {
                let known = self.lib.class(interface);
                let table = if known.flags & CLASS_NATIVE != 0 {
                    let name = format!("VfTable_I{}", known.name);
                    let at = class
                        .vars
                        .iter()
                        .position(|&var| self.lib.var(var).name == name);
                    let at = at.ok_or_else(|| format!("the class has no variable {name}"))?;
                    members.vars[at]
                } else {
                    0
                };
                data.interfaces.push((find.class(interface), table));
            }
        }
        for gone in old.all() {
            if !members.all().any(|index| index == gone) {
                package.trash(gone);
            }
        }
        for (var, place) in places {
            let at = self
                .lib
                .class(id)
                .vars
                .iter()
                .position(|&known| known == var);
            if let Some(at) = at {
                set_net_place(package, members.vars[at], place)?;
            }
        }
        let made = data.defaults;
        self.finish(package, id, index, data, members)?;
        let base = {
            let superclass = package.exports[index as usize - 1].superclass;
            let archetype = if superclass == 0 {
                0
            } else {
                defaults::default_object(package, superclass)
            };
            package.exports[made as usize - 1].archetype = archetype;
            defaults::find_below(below, package, archetype)
        };
        let blank = Scope {
            tokens: 0..0,
            start: 0,
            end: 0,
        };
        let scope = decl.defaults.as_ref().unwrap_or(&blank);
        let mut find = Finder::new(&self.lib, package);
        Defaults::new(&mut find, below, &source, scope, id).object(id, made, base)?;
        Ok(index)
    }

    /// Reads one property of an object of the class `class` from a text.
    pub fn property(
        &mut self,
        package: &mut Package,
        below: &[Package],
        class: &str,
        name: &str,
        value: &str,
    ) -> Result<Vec<u8>> {
        let class = self
            .lib
            .find_class(class)
            .ok_or_else(|| format!("no class {class} is known"))?;
        let source = Source::read(&format!("{name}={value}"))?;
        let scope = Scope {
            tokens: 0..source.tokens.len() - 1,
            start: 0,
            end: 0,
        };
        let sets = {
            let mut find = Finder::new(&self.lib, package);
            Defaults::new(&mut find, below, &source, &scope, class).properties(class)?
        };
        let set = sets.first().ok_or("the property has no value")?;
        let mut out = Vec::new();
        values::write_set(package, &mut out, set);
        Ok(out)
    }

    fn at(source: &Source, at: usize) -> impl Fn(String) -> String {
        let line = source.line(at);
        move |error| format!("line {line}: {error}")
    }

    fn declare_var(&mut self, source: &Source, decl: &VarDecl, outer: Outer) -> Result<VarId> {
        let of = self
            .lib
            .resolve(&decl.of, outer)
            .map_err(Self::at(source, decl.start))?;
        let of = if decl.count > 1 {
            Type::Fixed(Rc::new(of), decl.count)
        } else {
            of
        };
        let mut var = Var {
            name: decl.name.clone(),
            of,
            flags: decl.flags,
            inner_flags: 0,
            category: decl.category.clone().unwrap_or_else(|| "None".into()),
            outer,
        };
        self.set_flags(&mut var);
        Ok(self.lib.add_var(var))
    }

    /// Sets the flags a variable's type asks for.
    fn set_flags(&self, var: &mut Var) {
        let of = match &var.of {
            Type::Fixed(inner, _) => &**inner,
            other => other,
        };
        let native = var.flags & NATIVE != 0;
        let component =
            |id: ClassId| self.lib.is_component(id) || self.lib.is_named(id, "BioBaseComponent");
        match of {
            Type::Delegate(..) => var.flags |= NEEDS_CONSTRUCTOR,
            Type::Str if !native => var.flags |= NEEDS_CONSTRUCTOR,
            Type::Array(inner) => {
                if !native {
                    var.flags |= NEEDS_CONSTRUCTOR;
                }
                match &**inner {
                    Type::Class(id) if component(*id) => {
                        var.inner_flags |= COMPONENT;
                        var.flags |= COMPONENT;
                    }
                    Type::Delegate(..) => var.inner_flags |= NEEDS_CONSTRUCTOR,
                    Type::Str if !native => var.inner_flags |= NEEDS_CONSTRUCTOR,
                    Type::Struct(id) if !native && self.needs_constructor(*id) => {
                        var.inner_flags |= NEEDS_CONSTRUCTOR;
                    }
                    _ => {}
                }
            }
            Type::Class(id) if component(*id) => var.flags |= COMPONENT,
            Type::Struct(id) if !native && self.needs_constructor(*id) => {
                var.flags |= NEEDS_CONSTRUCTOR;
            }
            _ => {}
        }
    }

    fn needs_constructor(&self, id: StructId) -> bool {
        let known = self.lib.structure(id);
        known.vars.iter().any(|&var| {
            let var = self.lib.var(var);
            var.flags & NEEDS_CONSTRUCTOR != 0
                || matches!(var.of, Type::Struct(inner) if self.needs_constructor(inner))
        }) || known
            .parent
            .is_some_and(|parent| self.needs_constructor(parent))
    }

    fn check_member_var(&self, class: ClassId, id: VarId, at: usize, source: &Source) -> Result {
        let var = self.lib.var(id);
        let known = self.lib.member(Outer::Class(class), &var.name, true);
        if let Some(Symbol::Func(func)) = known
            && self.lib.func(func).outer == Outer::Class(class)
        {
            return Err(Self::at(source, at)(format!(
                "{} is a function already",
                var.name
            )));
        }
        let has_config = self
            .lib
            .parents(class)
            .any(|id| self.lib.class(id).flags & CLASS_CONFIG != 0);
        if var.flags & CONFIG != 0 && !has_config {
            return Err(Self::at(source, at)(
                "the class has no settings file".into(),
            ));
        }
        Ok(())
    }

    fn declare_func(&mut self, source: &Source, decl: &FuncDecl, outer: Outer) -> Result<FuncId> {
        let id = self.lib.add_func(Func {
            name: decl.name.clone(),
            flags: decl.flags,
            native: decl.native,
            precedence: decl.precedence,
            friendly: decl.friendly.clone(),
            result: None,
            parameters: Vec::new(),
            locals: Vec::new(),
            outer,
            up: None,
        });
        let slot = id.0 as usize;
        if let Some((of, flags)) = &decl.result {
            let result = VarDecl {
                name: "ReturnValue".into(),
                of: of.clone(),
                flags: *flags,
                count: 1,
                category: None,
                start: decl.start,
                default: None,
            };
            self.lib.funcs[slot].result =
                Some(self.declare_var(source, &result, Outer::Func(id))?);
        }
        for parameter in &decl.parameters {
            let known = &self.lib.func(id).parameters;
            let same =
                |&&var: &&VarId| self.lib.var(var).name.eq_ignore_ascii_case(&parameter.name);
            if known.iter().any(|var| same(&var)) {
                let what = format!("there are two parameters {}", parameter.name);
                return Err(Self::at(source, parameter.start)(what));
            }
            let var = self.declare_var(source, parameter, Outer::Func(id))?;
            self.lib.funcs[slot].parameters.push(var);
        }
        Ok(id)
    }

    /// Puts a function in the place of the one of its name.
    fn put_func(&mut self, outer: Outer, id: FuncId) {
        let name = self.lib.func(id).name.clone();
        let list = match outer {
            Outer::Class(class) => &self.lib.class(class).funcs,
            Outer::State(state) => &self.lib.state(state).funcs,
            _ => return,
        };
        let same = |&known: &FuncId| self.lib.func(known).name.eq_ignore_ascii_case(&name);
        let known = list.iter().position(same);
        let old = known.map(|at| list[at]);
        let list = match outer {
            Outer::Class(class) => &mut self.lib.classes[class.0 as usize].funcs,
            Outer::State(state) => &mut self.lib.states[state.0 as usize].funcs,
            _ => return,
        };
        put_at(list, known, id);
        if let Some(old) = old {
            self.lib.remove_operator(old);
        }
        if self.lib.func(id).flags & OPERATOR != 0 {
            self.lib.add_operator(id);
        }
    }

    /// Finds the function this one takes the place of, and checks that it
    /// can.
    fn check_func(&mut self, id: FuncId, at: usize, source: &Source) -> Result {
        let func = self.lib.func(id);
        let at = Self::at(source, at);
        let class = self
            .lib
            .class_of(func.outer)
            .ok_or("a function lies in no class")?;
        let in_state = matches!(func.outer, Outer::State(_));
        let mut up = None;
        if let Outer::State(state) = func.outer {
            let mut state = self.lib.state(state).parent;
            while let (Some(id), None) = (state, up) {
                let known = self.lib.state(id);
                let same = |&&f: &&FuncId| self.lib.func(f).name.eq_ignore_ascii_case(&func.name);
                up = known.funcs.iter().find(same).copied();
                state = known.parent;
            }
        }
        let above = if in_state {
            Some(class)
        } else {
            self.lib.class(class).parent
        };
        let up = up.or_else(|| above.and_then(|above| self.lib.find_func(above, &func.name)));
        let mut up = up.filter(|&up| self.lib.func(up).flags & PRIVATE == 0);
        if let Some(known) = up {
            let known_func = self.lib.func(known);
            if known_func.flags & FINAL != 0 {
                return Err(at(format!("{} of a class above is final", func.name)));
            }
            if !self
                .lib
                .type_equal(self.lib.result(id), self.lib.result(known))
            {
                return Err(at(format!(
                    "{} of a class above gives another type",
                    func.name
                )));
            }
            if known_func.parameters.len() != func.parameters.len() {
                if !in_state {
                    return Err(at(format!(
                        "{} of a class above takes other values",
                        func.name
                    )));
                }
                up = None;
            }
        }
        if up.is_none() && in_state && func.flags & FUNC_NET != 0 {
            return Err(at(
                "a state's function goes over the network only for its class's".into(),
            ));
        }
        if func.flags & library::flags::DELEGATE != 0 {
            let name = format!("__{}__Delegate", func.name);
            if !self
                .lib
                .class(class)
                .vars
                .iter()
                .any(|&var| self.lib.var(var).name == name)
            {
                return Err(at(format!(
                    "the delegate {} needs the variable {name}",
                    func.name
                )));
            }
        }
        self.lib.funcs[id.0 as usize].up = up;
        Ok(())
    }

    /// Reads a function's code.
    fn read_func(&mut self, source: &Source, id: FuncId, decl: &FuncDecl) -> Result<Read> {
        let mut code = None;
        if let Some(scope) = &decl.body {
            let mut read = Body::new(&mut self.lib, source, scope, Outer::Func(id))?.read(scope)?;
            // A last line that returns nothing says nothing.
            let last = read.lines.lines.last().map(|line| &line.node);
            if decl.result.is_none() && matches!(last, Some(Action::Return(None))) {
                read.lines.lines.pop();
            }
            code = Some(read);
        }
        let outer = self.lib.func(id).outer;
        let mut starts_set = false;
        for var in self.lib.func(id).locals.clone() {
            let mut known = self.lib.var(var).clone();
            self.set_flags(&mut known);
            let of = match &known.of {
                Type::Fixed(inner, _) => &**inner,
                other => other,
            };
            if let Type::Struct(of) = of {
                starts_set |= if self.lib.third {
                    self.lib.structure(*of).starts_set
                } else {
                    !matches!(outer, Outer::State(_))
                };
            }
            self.lib.vars[var.0 as usize] = known;
        }
        let flags = &mut self.lib.funcs[id.0 as usize].flags;
        *flags = if starts_set {
            *flags | HAS_DEFAULTS
        } else {
            *flags & !HAS_DEFAULTS
        };

        let mut defaults = Vec::new();
        let parameters = self.lib.func(id).parameters.clone();
        for (var, decl) in parameters.into_iter().zip(&decl.parameters) {
            if decl.flags & OPTIONAL == 0 {
                continue;
            }
            let Some(tokens) = &decl.default else {
                defaults.push((var, None));
                continue;
            };
            let scope = Scope {
                tokens: tokens.clone(),
                start: 0,
                end: 0,
            };
            let value = Body::new(&mut self.lib, source, &scope, Outer::Func(id))?.default()?;
            let of = self.lib.var(var).of.clone();
            if !self
                .lib
                .accepts(&of, self.lib.type_of(&value).as_ref(), false)
            {
                let what = format!("{} takes another type of value", decl.name);
                return Err(Self::at(source, decl.start)(what));
            }
            defaults.push((var, Some(self.lib.convert(&of, value))));
        }
        Ok(Read {
            id,
            code,
            defaults,
            start: decl.start,
            end: decl.end,
        })
    }

    fn declare_state(
        &mut self,
        source: &Source,
        decl: &StateDecl,
        class: ClassId,
    ) -> Result<StateId> {
        let above = self.lib.class(class).parent;
        let above = above.and_then(|above| self.lib.find_state(above, &decl.name));
        let parent = match (&decl.parent, above) {
            (None, above) => above,
            (Some(_), Some(_)) => {
                return Err(format!(
                    "the state {} is also in a class above: it extends that",
                    decl.name
                ));
            }
            (Some(name), None) => {
                let found = self.lib.find_state(class, name);
                Some(found.ok_or_else(|| format!("no state {name} exists"))?)
            }
        };
        let id = StateId(self.lib.states.len() as u32);
        self.lib.states.push(State {
            name: decl.name.clone(),
            parent,
            flags: decl.flags,
            ignores: decl.ignores,
            funcs: Vec::new(),
            outer: class,
        });
        let states = &self.lib.class(class).states;
        let same = |&known: &StateId| self.lib.state(known).name.eq_ignore_ascii_case(&decl.name);
        let known = states.iter().position(same);
        put_at(&mut self.lib.classes[class.0 as usize].states, known, id);
        for func in &decl.funcs {
            let func = self.declare_func(source, func, Outer::State(id))?;
            self.lib.states[id.0 as usize].funcs.push(func);
        }
        for (func, decl) in self
            .lib
            .state(id)
            .funcs
            .clone()
            .into_iter()
            .zip(&decl.funcs)
        {
            self.check_func(func, decl.start, source)?;
        }
        Ok(id)
    }

    fn fill_state(&mut self, source: &Source, id: StateId, decl: &StateDecl) -> Result<ReadState> {
        let mut code =
            Body::new(&mut self.lib, source, &decl.body, Outer::State(id))?.read(&decl.body)?;
        if matches!(
            code.lines.lines.last().map(|line| &line.node),
            Some(Action::Stop)
        ) {
            code.lines.lines.pop();
        }
        let funcs = self
            .lib
            .state(id)
            .funcs
            .clone()
            .into_iter()
            .zip(&decl.funcs);
        let funcs = funcs.map(|(func, decl)| self.read_func(source, func, decl));
        Ok(ReadState {
            id,
            funcs: funcs.collect::<Result<_>>()?,
            code,
            start: decl.body.start,
        })
    }

    fn read_state(
        &mut self,
        source: &Source,
        decl: &StateDecl,
        class: ClassId,
    ) -> Result<ReadState> {
        let id = self.declare_state(source, decl, class)?;
        self.fill_state(source, id, decl)
    }

    fn declare_enum(&mut self, decl: &EnumDecl, outer: Outer) -> EnumId {
        self.lib.replace_enum(Enum {
            name: decl.name.clone(),
            values: decl.values.clone(),
            outer,
        })
    }

    fn declare_struct(&mut self, decl: &StructDecl, outer: Outer) -> StructId {
        let id = self.lib.replace_struct(Struct {
            name: decl.name.clone(),
            parent: None,
            flags: decl.flags,
            vars: Vec::new(),
            structs: Vec::new(),
            outer,
            defaults: Rc::default(),
            starts_set: decl
                .defaults
                .as_ref()
                .is_some_and(|scope| !scope.tokens.is_empty()),
        });
        for inner in &decl.structs {
            let inner = self.declare_struct(inner, Outer::Struct(id));
            self.lib.structs[id.0 as usize].structs.push(inner);
        }
        id
    }

    fn fill_struct(&mut self, source: &Source, id: StructId, decl: &StructDecl) -> Result {
        let slot = id.0 as usize;
        if let Some(name) = &decl.parent {
            let outer = self.lib.structure(id).outer;
            match self.lib.resolve(&TypeName::Word(name.clone()), outer)? {
                Type::Struct(parent) => self.lib.structs[slot].parent = Some(parent),
                _ => return Err(format!("{name} is no struct")),
            }
        }
        for (inner, decl) in self
            .lib
            .structure(id)
            .structs
            .clone()
            .into_iter()
            .zip(&decl.structs)
        {
            self.fill_struct(source, inner, decl)?;
        }
        for decl in &decl.vars {
            let var = self.declare_var(source, decl, Outer::Struct(id))?;
            self.lib.structs[slot].vars.push(var);
        }
        if self.has_components(id) {
            self.lib.structs[slot].flags |= STRUCT_COMPONENTS;
        }
        Ok(())
    }

    fn has_components(&mut self, id: StructId) -> bool {
        let mut has = false;
        for var in self.lib.structure(id).vars.clone() {
            let known = self.lib.var(var);
            has |= known.flags & COMPONENT != 0;
            let mut of = &known.of;
            while let Type::Fixed(inner, _) | Type::Array(inner) = of {
                of = inner;
            }
            if let Type::Struct(inner) = *of {
                let flags = self.lib.structure(inner).flags;
                if flags & STRUCT_COMPONENTS != 0 || self.has_components(inner) {
                    self.lib.vars[var.0 as usize].flags |= COMPONENT;
                    has = true;
                }
            }
        }
        has
    }

    fn struct_defaults(
        &mut self,
        source: &Source,
        id: StructId,
        decl: &StructDecl,
        package: &mut Package,
        below: &[Package],
    ) -> Result {
        for (inner, decl) in self
            .lib
            .structure(id)
            .structs
            .clone()
            .into_iter()
            .zip(&decl.structs)
        {
            self.struct_defaults(source, inner, decl, package, below)?;
        }
        if let Some(scope) = &decl.defaults {
            let class = self
                .lib
                .class_of(Outer::Struct(id))
                .ok_or("a struct lies in no class")?;
            let sets = {
                let mut find = Finder::new(&self.lib, package);
                Defaults::new(&mut find, below, source, scope, class).structure(id)?
            };
            self.lib.structs[id.0 as usize].defaults = Rc::new(sets);
        }
        Ok(())
    }

    fn read_struct(
        &mut self,
        source: &Source,
        decl: &StructDecl,
        outer: Outer,
        known: bool,
        package: &mut Package,
        below: &[Package],
    ) -> Result<StructId> {
        if known
            && self
                .lib
                .find_struct(&decl.name)
                .is_some_and(|id| self.lib.structure(id).flags & STRUCT_NATIVE != 0)
        {
            return Err(format!(
                "the struct {} is the engine's: it cannot change",
                decl.name
            ));
        }
        let id = self.declare_struct(decl, outer);
        self.fill_struct(source, id, decl)?;
        self.struct_defaults(source, id, decl, package, below)?;
        Ok(id)
    }

    fn declare_class(
        &mut self,
        package: &Package,
        outer: i32,
        decl: &ClassDecl,
    ) -> Result<ClassId> {
        let find = |name: &str| {
            self.lib
                .find_class(name)
                .ok_or_else(|| format!("no class {name} exists"))
        };
        let parent = find(&decl.parent)?;
        let within = decl.within.as_deref().map(find).transpose()?;
        let interfaces = decl.interfaces.iter().map(|name| find(name));
        let interfaces = interfaces.collect::<Result<Vec<_>>>()?;
        let native = |id: ClassId| self.lib.class(id).flags & CLASS_NATIVE != 0;
        let is_native = decl.flags & CLASS_NATIVE != 0;
        if is_native && !native(parent) || !is_native && interfaces.iter().any(|&id| native(id)) {
            return Err(
                "a native class extends a native one, and it alone takes native interfaces".into(),
            );
        }
        let mut flags = decl.flags;
        let mut config = decl.config.clone();
        for above in self.lib.parents(parent) {
            let above = self.lib.class(above);
            flags |= above.flags & CLASS_INHERIT;
            if flags & CLASS_CONFIG != 0 && config.eq_ignore_ascii_case("None") {
                config.clone_from(&above.config);
            }
        }
        let interface = self.lib.class(parent).interface
            || self
                .lib
                .class(parent)
                .name
                .eq_ignore_ascii_case("Interface");
        if interface {
            flags |= CLASS_INTERFACE;
        }
        let path = if outer == 0 {
            format!("{}.{}", package.file, decl.name)
        } else {
            format!("{}.{}", package.path(outer), decl.name)
        };
        let class = Class {
            name: decl.name.clone(),
            path,
            parent: Some(parent),
            within,
            flags,
            config,
            interfaces,
            interface,
            ..Class::default()
        };
        let id = match self.lib.find_class(&decl.name) {
            Some(id) => {
                self.change_table(id, Vec::new());
                self.lib.classes[id.0 as usize] = class;
                id
            }
            None => self
                .lib
                .add_class(class)
                .ok_or("the class exists already")?,
        };
        self.lib.add_own(id);
        Ok(id)
    }

    /// Numbers the functions of a class of the third game: those of the
    /// class above first, then its own.
    fn number(&mut self, id: ClassId) {
        let class = self.lib.class(id);
        let above = class
            .parent
            .map(|parent| self.lib.class(parent).table.clone())
            .unwrap_or_default();
        let has =
            |list: &[String], name: &str| list.iter().any(|known| known.eq_ignore_ascii_case(name));
        let mut table = Vec::new();
        if !class.interface {
            table.clone_from(&above);
            for func in class.funcs.iter().map(|&func| self.lib.func(func)) {
                let numbered = func.flags & FINAL == 0 || func.flags & EVENT != 0;
                if numbered && !has(&above, &func.name) {
                    table.push(func.name.clone());
                }
            }
        }
        let old = &class.table;
        let same = old.len() == table.len()
            && old.iter().all(|name| has(&table, name))
            && old
                .iter()
                .zip(&above)
                .all(|(a, b)| a.eq_ignore_ascii_case(b));
        if !same {
            self.change_table(id, table);
        }
    }

    fn change_table(&mut self, id: ClassId, table: Vec<String>) {
        let class = &mut self.lib.classes[id.0 as usize];
        let old = std::mem::replace(&mut class.table, table);
        let moved = old.into_iter().enumerate().map(|(place, name)| Moved {
            class: class.name.clone(),
            name,
            place,
        });
        self.moved.extend(moved);
    }

    /// Corrects the calls that still have a function in the place it had
    /// before its class changed: they would reach another one. Mod Manager
    /// leaves that to the mods.
    pub fn renumber(&self, package: &mut Package, types: &Types) -> Result {
        // None once two classes disagree on one.
        let mut places: HashMap<(String, usize), Option<usize>> = HashMap::new();
        for Moved { class, name, place } in &self.moved {
            let Some(class) = self.lib.find_class(class) else {
                continue;
            };
            let mut table = self.lib.class(class).table.iter();
            let now = table.position(|known| known.eq_ignore_ascii_case(name));
            if now == Some(*place) {
                continue;
            }
            let mut ids = (0..self.lib.classes.len()).map(|id| ClassId(id as u32));
            let elsewhere = ids.any(|id| {
                let known = self.lib.class(id).table.get(*place);
                known.is_some_and(|known| known.eq_ignore_ascii_case(name))
                    && !self.lib.parents(id).any(|above| above == class)
            });
            let now = now.filter(|_| !elsewhere);
            places
                .entry((name.to_ascii_lowercase(), *place))
                .and_modify(|known| *known = known.filter(|_| *known == now))
                .or_insert(now);
        }
        if places.is_empty() {
            return Ok(());
        }
        for index in 1..=package.exports.len() as i32 {
            if !matches!(package.class_name(index), "Function" | "State") {
                continue;
            }
            let mut data = package.data(index)?.into_owned();
            let mut changed = false;
            for field in super::binary::fields(package, types, index, &data)? {
                if field.what != What::Place {
                    continue;
                }
                let mut r = Reader::new(&data, field.at - 8);
                let name = package.name([r.i32()?, r.i32()?]).to_string();
                let place = usize::from(r.u16()?);
                if let Some(&Some(now)) = places.get(&(name.to_ascii_lowercase(), place)) {
                    let now = u16::try_from(now).map_err(|_| "a class has too many functions")?;
                    data[field.at..field.at + 2].copy_from_slice(&now.to_le_bytes());
                    changed = true;
                }
            }
            if changed {
                package.set_data(index, data);
            }
        }
        Ok(())
    }

    /// Writes a class once its members are there.
    fn finish(
        &self,
        package: &mut Package,
        id: ClassId,
        index: i32,
        mut data: ClassData,
        members: Members,
    ) -> Result {
        let class = self.lib.class(id);
        let funcs = || {
            self.lib
                .parents(id)
                .flat_map(|id| &self.lib.class(id).funcs)
        };
        data.state.probes = probes(funcs().map(|&func| self.lib.func(func)));
        let auto = |state: &StateId| self.lib.state(*state).flags & 2 != 0;
        let has_auto = self
            .lib
            .parents(id)
            .any(|id| self.lib.class(id).states.iter().any(auto));
        data.state.flags = if has_auto { 0 } else { 2 };
        for above in self.lib.parents(id) {
            let above_class = self.lib.class(above);
            let own = if above == id { u32::MAX } else { CLASS_INHERIT };
            let vars = above_class
                .vars
                .iter()
                .map(|&var| var_class_flags(&self.lib, var));
            data.flags |= vars.fold(above_class.flags, |flags, more| flags | more) & own;
        }
        data.state.ignores = u64::MAX;
        data.state.labels = u16::MAX;
        data.state.funcs = members
            .funcs
            .iter()
            .map(|&func| (package.exports[func as usize - 1].name, func))
            .collect();
        if members.changed {
            let all: Vec<i32> = members.all().collect();
            data.state.body.children = all.first().copied().unwrap_or(0);
            for (i, &member) in all.iter().enumerate() {
                set_next(package, member, all.get(i + 1).copied().unwrap_or(0))?;
            }
        }
        if self.lib.third {
            let mut find = Finder::new(&self.lib, package);
            data.table.clear();
            for name in &class.table {
                let func = self
                    .lib
                    .find_func(id, name)
                    .ok_or_else(|| format!("{name} is lost"))?;
                data.table.push(find.func(func));
            }
        }
        data.write(package, index);
        Ok(())
    }
}

/// The functions among these the engine asks for by number.
fn probes<'f>(funcs: impl Iterator<Item = &'f Func>) -> u64 {
    funcs
        .filter(|func| func.flags & DEFINED != 0)
        .filter_map(|func| {
            PROBES
                .iter()
                .position(|probe| probe.eq_ignore_ascii_case(&func.name))
        })
        .fold(0, |mask, bit| mask | 1 << bit)
}

/// What a class is, once it has this variable.
fn var_class_flags(lib: &Library, id: VarId) -> u32 {
    let var = lib.var(id);
    let mut flags = 0;
    for (of, class) in [
        (COMPONENT, CLASS_COMPONENTS),
        (CROSS_LEVEL, CLASS_CROSS_LEVEL),
        (LOCALIZED, CLASS_LOCALIZED),
    ] {
        if var.flags & of != 0 {
            flags |= class;
        }
    }
    if is_instanced(lib, id) {
        flags | CLASS_INSTANCED
    } else {
        flags
    }
}

fn is_instanced(lib: &Library, id: VarId) -> bool {
    let var = lib.var(id);
    let of = match &var.of {
        Type::Fixed(inner, _) => &**inner,
        other => other,
    };
    match of {
        Type::Array(_) => var.inner_flags & NEEDS_CONSTRUCTOR != 0,
        Type::Struct(id) => lib
            .structure(*id)
            .vars
            .iter()
            .any(|&var| is_instanced(lib, var)),
        Type::Class(_) => var.flags & NEEDS_CONSTRUCTOR != 0,
        _ => false,
    }
}

fn put_at<T>(list: &mut Vec<T>, at: Option<usize>, item: T) {
    match at {
        Some(at) => list[at] = item,
        None => list.push(item),
    }
}

/// What a class holds, each kind in its order: the one the engine reads
/// them in.
#[derive(Default)]
struct Members {
    vars: Vec<i32>,
    funcs: Vec<i32>,
    states: Vec<i32>,
    structs: Vec<i32>,
    enums: Vec<i32>,
    consts: Vec<i32>,
    changed: bool,
}

impl Members {
    fn read(package: &Package, data: &ClassData) -> Result<Self> {
        let mut members = Self::default();
        let mut next = data.state.body.children;
        while next > 0 {
            let index = next;
            next = library::field(package, index, &package.data(index)?)?.1;
            match package.class_name(index) {
                "Function" => {}
                "State" => members.states.push(index),
                "ScriptStruct" => members.structs.push(index),
                "Enum" => members.enums.push(index),
                "Const" => members.consts.push(index),
                _ => members.vars.push(index),
            }
        }
        members.funcs = data
            .state
            .funcs
            .iter()
            .map(|&(_, func)| func)
            .filter(|&func| func > 0)
            .collect();
        Ok(members)
    }

    fn all(&self) -> impl Iterator<Item = i32> + '_ {
        let lists = [
            &self.vars,
            &self.funcs,
            &self.states,
            &self.structs,
            &self.enums,
            &self.consts,
        ];
        lists.into_iter().flatten().copied()
    }

    fn named(&self, package: &Package, list: &[i32], name: &str) -> Option<i32> {
        let same = |index: &&i32| {
            package
                .object_name(**index)
                .to_string()
                .eq_ignore_ascii_case(name)
        };
        list.iter().find(same).copied()
    }

    fn find(
        &mut self,
        package: &Package,
        list: impl Fn(&mut Self) -> &mut Vec<i32>,
        name: &str,
    ) -> Option<usize> {
        let same = |index: &i32| {
            package
                .object_name(*index)
                .to_string()
                .eq_ignore_ascii_case(name)
        };
        list(self).iter().position(same)
    }

    /// Puts a member in its list, in the place of the old one if any.
    fn put(
        &mut self,
        list: impl Fn(&mut Self) -> &mut Vec<i32>,
        at: Option<usize>,
        new: i32,
        old: Option<i32>,
    ) {
        put_at(list(self), at, new);
        self.changed |= old != Some(new);
    }
}

/// Gives a member the name its script writes, when only its case differs.
fn rename(package: &mut Package, index: i32, name: &str) {
    let name = Name::parse(name);
    if package.object_name(index).to_string() != name.to_string() {
        let raw = package.put_name(&name);
        let outer = package.outer(index);
        package.place(index, outer, raw);
    }
}

/// Writes a variable. One of another kind is emptied first.
fn write_var(find: &mut Finder<'_>, id: VarId, existing: Option<i32>, outer: i32) -> Result<i32> {
    let var = find.lib.var(id).clone();
    let (of, count) = match &var.of {
        Type::Fixed(inner, count) => ((**inner).clone(), *count),
        other => (other.clone(), 1),
    };
    let raw = RawVar {
        name: var.name,
        of,
        count,
        flags: var.flags,
        inner_flags: var.inner_flags,
        category: var.category,
    };
    raw.write(find, existing, outer)
}

struct RawVar {
    name: String,
    of: Type,
    count: i32,
    flags: u64,
    inner_flags: u64,
    category: String,
}

impl RawVar {
    fn write(self, find: &mut Finder<'_>, existing: Option<i32>, outer: i32) -> Result<i32> {
        let class = find.lib.property_class(&self.of);
        let known = existing.filter(|&index| {
            let is = find.package.class_name(index);
            is == class || is == "MapProperty"
        });
        if let (Some(old), None) = (existing, known) {
            find.package.trash(old);
        }
        let index = match known {
            Some(index) => {
                rename(find.package, index, &self.name);
                index
            }
            None => find.make(class, outer, &self.name),
        };
        let mut data = Vec::new();
        let (mut base, mut next, mut counter, mut inner) = (0, 0, 0, 0);
        if known.is_some() {
            let old = find.package.data(index)?.into_owned();
            let (old_base, old_next, mut r) = library::field(find.package, index, &old)?;
            data.extend(&old[..r.at - 8]);
            (base, next) = (old_base, old_next);
            r.i32()?;
            let flags = r.u64()?;
            r.take(8)?;
            counter = r.i32()?;
            if flags & NET != 0 {
                r.u16()?;
            }
            inner = r.i32().unwrap_or(0);
        } else {
            data.extend(new_head(find.package));
        }
        let mut flags = self.flags;
        if matches!(self.of, Type::Class(_))
            && flags & (EDIT_INLINE | EXPORT_OBJECT | COMPONENT) == EDIT_INLINE | EXPORT_OBJECT
        {
            flags |= NEEDS_CONSTRUCTOR;
        }
        put(&mut data, base);
        put(&mut data, next);
        put(&mut data, self.count);
        data.extend(flags.to_le_bytes());
        for part in find.package.put_name(&Name::parse(&self.category)) {
            put(&mut data, part);
        }
        put(&mut data, counter);
        if flags & NET != 0 {
            data.extend([0; 2]);
        }
        match &self.of {
            Type::Byte | Type::Mask4 => put(&mut data, 0),
            Type::Enum(of) => put(&mut data, find.enumeration(*of)),
            Type::Struct(of) => put(&mut data, find.structure(*of)),
            Type::Class(of) => put(&mut data, find.class(*of)),
            Type::ClassOf(of) => {
                let class = entry(find.package, "Core.Class", Some("Class"));
                put(&mut data, class);
                put(&mut data, find.class(*of));
            }
            Type::Delegate(func, _) => {
                let func = find.func(*func);
                put(&mut data, func);
                put(
                    &mut data,
                    if self.name.ends_with("__Delegate") {
                        0
                    } else {
                        func
                    },
                );
            }
            Type::Array(of) => {
                // What it holds takes some of its flags.
                const SHARED: u64 = EXPORT_OBJECT
                    | EDIT_INLINE
                    | 0x1000_0000
                    | LOCALIZED
                    | COMPONENT
                    | CONFIG
                    | 0x20000
                    | 0x10_0000
                    | 0x2000_0000
                    | 0x8000_0000
                    | CROSS_LEVEL;
                let raw = RawVar {
                    name: self.name.clone(),
                    of: (**of).clone(),
                    count: 1,
                    flags: self.inner_flags,
                    inner_flags: 0,
                    category: "None".into(),
                };
                let old = (known.is_some() && inner > 0).then_some(inner);
                let inner = raw.write(find, old, index)?;
                add_flags(find.package, inner, flags & SHARED)?;
                put(&mut data, inner);
            }
            _ => {}
        }
        find.package.set_data(index, data);
        Ok(index)
    }
}

fn add_flags(package: &mut Package, index: i32, flags: u64) -> Result {
    let mut data = package.data(index)?.into_owned();
    let at = library::field(package, index, &data)?.2.at + 4;
    let known = u64::from_le_bytes(data[at..at + 8].try_into().unwrap_or_default());
    data[at..at + 8].copy_from_slice(&(known | flags).to_le_bytes());
    package.set_data(index, data);
    Ok(())
}

/// Writes where the condition a variable is sent under starts.
fn set_net_place(package: &mut Package, index: i32, place: u16) -> Result {
    let mut data = package.data(index)?.into_owned();
    let at = library::field(package, index, &data)?.2.at + 24;
    data[at..at + 2].copy_from_slice(&place.to_le_bytes());
    package.set_data(index, data);
    Ok(())
}

fn chain(package: &Package, first: i32) -> Result<Vec<i32>> {
    let mut all = Vec::new();
    let mut next = first;
    while next > 0 {
        all.push(next);
        next = library::field(package, next, &package.data(next)?)?.1;
    }
    Ok(all)
}

/// Links some members one after the other, and returns the first.
fn link(package: &mut Package, all: &[i32]) -> Result<i32> {
    for (i, &index) in all.iter().enumerate() {
        set_next(package, index, all.get(i + 1).copied().unwrap_or(0))?;
    }
    Ok(all.first().copied().unwrap_or(0))
}

fn write_func(
    find: &mut Finder<'_>,
    source: &Source,
    read: &Read,
    existing: Option<i32>,
    outer: i32,
) -> Result<i32> {
    let lib = find.lib;
    let func = lib.func(read.id);
    let index = match existing {
        Some(index) => {
            rename(find.package, index, &func.name);
            index
        }
        None => {
            let index = find.make("Function", outer, &func.name);
            let mut head = find.package.data(index)?.into_owned();
            head.resize(head.len() + 40, 0);
            find.package.set_data(index, head);
            index
        }
    };
    let mut data = FuncData::read(find.package, index)?;
    let mut old = chain(find.package, data.body.children)?.into_iter();
    let mut members = Vec::new();
    for var in func
        .parameters
        .iter()
        .chain(&func.result)
        .chain(&func.locals)
        .copied()
    {
        let class = lib.property_class(&lib.var(var).of);
        let mut known = None;
        for index in old.by_ref() {
            if find.package.class_name(index) == class {
                known = Some(index);
                break;
            }
            find.package.trash(index);
        }
        members.push(write_var(find, var, known, index)?);
    }
    for index in old {
        find.package.trash(index);
    }
    data.body.children = link(find.package, &members)?;
    let base = func.up.map_or(0, |up| find.func(up));
    data.body.base = base;
    find.package.exports[index as usize - 1].superclass = base;
    data.flags = func.flags;
    data.native = func.native;
    data.precedence = func.precedence;
    if find.package.game != Game::Le3 {
        let friendly = Name::parse(func.friendly.as_deref().unwrap_or(&func.name));
        data.friendly = find.package.put_name(&friendly);
    }
    // The code points at the variables just written.
    data.write(find.package, index);
    let class = lib
        .class_of(func.outer)
        .ok_or("a function lies in no class")?;
    let emitter = Emitter::new(find, source, read.start, class);
    let script = emitter.function(read.id, read.code.as_ref(), &read.defaults, read.end)?;
    take_script(&mut data.body, script);
    data.write(find.package, index);
    Ok(index)
}

fn take_script(body: &mut objects::Body, script: Script) {
    body.memory = script.memory;
    body.script = script.bytes;
}

fn write_state(
    find: &mut Finder<'_>,
    source: &Source,
    read: &ReadState,
    existing: Option<i32>,
    outer: i32,
) -> Result<i32> {
    let lib = find.lib;
    let state = lib.state(read.id);
    let index = match existing {
        Some(index) => {
            rename(find.package, index, &state.name);
            index
        }
        None => {
            let index = find.make("State", outer, &state.name);
            let mut head = find.package.data(index)?.into_owned();
            head.resize(head.len() + 46, 0);
            find.package.set_data(index, head);
            index
        }
    };
    let mut data = StateData::read(find.package, index)?;
    let states = std::iter::successors(Some(read.id), |&id| lib.state(id).parent);
    data.probes = probes(
        states
            .flat_map(|id| &lib.state(id).funcs)
            .map(|&func| lib.func(func)),
    );
    data.ignores = state.ignores;
    data.flags = state.flags;
    let mut old = chain(find.package, data.body.children)?;
    let mut funcs = Vec::new();
    for read in &read.funcs {
        let name = &lib.func(read.id).name;
        let same = |&index: &i32| {
            find.package
                .object_name(index)
                .to_string()
                .eq_ignore_ascii_case(name)
        };
        let known = old.iter().position(same).map(|at| old.remove(at));
        funcs.push(write_func(find, source, read, known, index)?);
    }
    for index in old {
        find.package.trash(index);
    }
    data.body.children = link(find.package, &funcs)?;
    let named = |&func: &i32| (find.package.exports[func as usize - 1].name, func);
    data.funcs = funcs.iter().map(named).collect();
    let base = state.parent.map_or(0, |parent| find.state(parent));
    data.body.base = base;
    find.package.exports[index as usize - 1].superclass = base;
    data.write(find.package, index);
    let script = Emitter::new(find, source, read.start, state.outer).state(&read.code)?;
    data.labels = script.labels;
    take_script(&mut data.body, script);
    data.write(find.package, index);
    Ok(index)
}

fn write_struct(
    find: &mut Finder<'_>,
    id: StructId,
    existing: Option<i32>,
    outer: i32,
) -> Result<i32> {
    let lib = find.lib;
    let known = lib.structure(id);
    let index = match existing {
        Some(index) => {
            rename(find.package, index, &known.name);
            index
        }
        None => {
            let index = find.make("ScriptStruct", outer, &known.name);
            let mut head = find.package.data(index)?.into_owned();
            head.resize(head.len() + 24, 0);
            find.package.set_data(index, head);
            index
        }
    };
    let mut data = StructData::read(find.package, index)?;
    let mut old = chain(find.package, data.body.children)?;
    let mut take = |package: &Package, name: &str, is_struct: bool| {
        let at = old.iter().position(|&index| {
            (package.class_name(index) == "ScriptStruct") == is_struct
                && package
                    .object_name(index)
                    .to_string()
                    .eq_ignore_ascii_case(name)
        });
        at.map(|at| old.remove(at))
    };
    let mut structs = Vec::new();
    for &inner in &known.structs {
        let old = take(find.package, &lib.structure(inner).name, true);
        structs.push(write_struct(find, inner, old, index)?);
    }
    let mut members = Vec::new();
    for &var in &known.vars {
        let old = take(find.package, &lib.var(var).name, false);
        members.push(write_var(find, var, old, index)?);
    }
    for index in old {
        find.package.trash(index);
    }
    members.extend(structs);
    data.body.children = link(find.package, &members)?;
    data.body.base = known.parent.map_or(0, |parent| find.structure(parent));
    find.package.exports[index as usize - 1].superclass = data.body.base;
    data.flags = known.flags;
    let mut sets = lib.defaults(id, false);
    if known.parent.is_some() {
        let blank = lib.blanks(id, false);
        sets.retain(|set| !blank.contains(set));
    }
    data.defaults.clear();
    values::write_sets(find.package, &mut data.defaults, &sets);
    data.write(find.package, index);
    Ok(index)
}

/// Writes a member with no code: what a field starts with, then `tail`.
fn write_plain(
    find: &mut Finder<'_>,
    class: &str,
    name: &str,
    existing: Option<i32>,
    outer: i32,
    tail: &[u8],
) -> Result<i32> {
    let index = match existing {
        Some(index) => {
            rename(find.package, index, name);
            index
        }
        None => {
            let index = find.make(class, outer, name);
            let mut head = find.package.data(index)?.into_owned();
            head.resize(head.len() + 8, 0);
            find.package.set_data(index, head);
            index
        }
    };
    let mut data = find.package.data(index)?.into_owned();
    let at = library::field(find.package, index, &data)?.2.at;
    data.truncate(at);
    data.extend(tail);
    find.package.set_data(index, data);
    Ok(index)
}

fn write_enum(find: &mut Finder<'_>, id: EnumId, existing: Option<i32>, outer: i32) -> Result<i32> {
    let known = find.lib.enumeration(id);
    let mut tail = Vec::new();
    put(&mut tail, known.values.len() as i32 + 1);
    for value in known.values.iter().chain([&last_value(known)]) {
        for part in find.package.put_name(&Name::parse(value)) {
            put(&mut tail, part);
        }
    }
    write_plain(find, "Enum", &known.name, existing, outer, &tail)
}

/// The value that counts an enum's others: what they all start with, else
/// the enum's name, then `_MAX`.
fn last_value(known: &Enum) -> String {
    let first = known
        .values
        .iter()
        .min_by_key(|value| value.len())
        .map_or("", |value| value);
    let shared = (0..first.len())
        .find(|&i| {
            known
                .values
                .iter()
                .any(|value| value.as_bytes()[i] != first.as_bytes()[i])
        })
        .unwrap_or(first.len());
    match first[..shared].rfind('_') {
        Some(at) if at > 0 => format!("{}_MAX", &first[..at]),
        _ => format!("{}_MAX", known.name),
    }
}

fn write_const(
    find: &mut Finder<'_>,
    name: &str,
    value: &str,
    existing: Option<i32>,
    outer: i32,
) -> Result<i32> {
    let mut tail = Vec::new();
    super::package::put_string(&mut tail, value, find.package.game);
    write_plain(find, "Const", name, existing, outer, &tail)
}

/// Adds a package that must be there under its own name: a class in it is
/// found by the two.
pub fn add_holder(package: &mut Package, name: &str) -> i32 {
    if let Some(known) = package.find_class(name, "Package") {
        return known;
    }
    let class = super::port::class_import(package, "Core", "Package");
    let head = new_head(package);
    let index = new_export(package, class, 0, name, head);
    let export = &mut package.exports[index as usize - 1];
    export.flags |= FLAG_PUBLIC;
    export.export_flags |= EXPORT_FORCED;
    index
}

/// Adds the class all others come from.
#[cfg(test)]
pub fn object_class(package: &mut Package) {
    let object = new_export(package, 0, 0, "Object", Vec::new());
    let mut data = ClassData::blank(package);
    data.defaults = object;
    data.write(package, object);
}

#[cfg(test)]
mod tests {
    use super::super::package::Game;
    use super::super::tests::empty;
    use super::*;

    /// A package with the class all others come from.
    fn with_object(game: Game) -> Package {
        let mut package = empty(game, "SFXGame");
        object_class(&mut package);
        package
    }

    #[test]
    fn a_call_follows_a_function_whose_place_changes() {
        let mut package = with_object(Game::Le3);
        let mut compiler = Compiler::new(&[], &package).unwrap();
        let mut class = |package: &mut Package, known: Option<i32>, name: &str, text: &str| {
            compiler.class(package, &[], 0, known, name, text).unwrap()
        };
        let old = "class Thing; function First() {} function Second() {}";
        let thing = class(&mut package, None, "Thing", old);
        let text = "class Other; function Go(Thing T) { T.Second(); }";
        class(&mut package, None, "Other", text);
        let new = "class Thing; function Second() {} function First() {}";
        class(&mut package, Some(thing), "Thing", new);
        let place = |package: &Package| {
            let go = package.find_export("Other.Go").unwrap();
            let mut call = vec![0x65];
            put(&mut call, package.find_name("Second").unwrap());
            put(&mut call, 0);
            let data = package.data(go).unwrap();
            let at = data.windows(9).position(|part| part == call).unwrap();
            data[at + 9]
        };
        assert_eq!(place(&package), 1);
        compiler.renumber(&mut package, &Types::default()).unwrap();
        assert_eq!(place(&package), 0);
    }

    #[test]
    fn a_new_class_points_at_its_own_members_whatever_their_order() {
        let mut package = with_object(Game::Le1);
        let text = "class Thing;
            var array<Part> Parts;
            struct Part { var int Size; };
            function int First(Thing.Part P) { return Second(P); }
            enum EWay { Up, Down };
            var EWay EWay;
            function EWay Turned() { EWay = EWay.Down; return EWay; }
            function int Second(Part P) { return P.Size; }";
        let mut compiler = Compiler::new(&[], &package).unwrap();
        let class = compiler
            .class(&mut package, &[], 0, None, "Thing", text)
            .unwrap();
        for i in 1..=package.imports.len() as i32 {
            let path = package.path(-i);
            assert!(!path.starts_with("Thing"), "{path}");
        }
        let holds = |of: &str, what: &str| {
            let data = package.data(package.find_export(of).unwrap()).unwrap();
            let what = package.find_export(what).unwrap().to_le_bytes();
            assert!(data.windows(4).any(|part| part == what), "{of}");
        };
        holds("Thing.First.P", "Thing.Part");
        holds("Thing.Parts.Parts", "Thing.Part");
        holds("Thing.Second", "Thing.Part.Size");
        assert_eq!(package.path(class), "Thing");
    }
}
