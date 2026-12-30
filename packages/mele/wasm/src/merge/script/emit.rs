//! Turns code into the engine's own, as the compiler Mod Manager uses does.

use std::collections::{HashMap, HashSet, VecDeque};

use super::super::package::{Game, Name, Package};
use super::super::port::class_import;
use super::Result;
use super::lex::Source;
use super::library::{Library, flags::*};
use super::objects::{entry, new_export, new_head};
use super::tree::*;

mod code {
    pub const LOCAL: u8 = 0x00;
    pub const INSTANCE: u8 = 0x01;
    pub const DEFAULT: u8 = 0x02;
    pub const RETURN: u8 = 0x04;
    pub const SWITCH: u8 = 0x05;
    pub const JUMP: u8 = 0x06;
    pub const JUMP_IF_NOT: u8 = 0x07;
    pub const STOP: u8 = 0x08;
    pub const ASSERT: u8 = 0x09;
    pub const CASE: u8 = 0x0A;
    pub const NOTHING: u8 = 0x0B;
    pub const LABELS: u8 = 0x0C;
    pub const GOTO_LABEL: u8 = 0x0D;
    pub const EAT_RESULT: u8 = 0x0E;
    pub const LET: u8 = 0x0F;
    pub const LIST_PLACE: u8 = 0x10;
    pub const NEW: u8 = 0x11;
    pub const CLASS_CONTEXT: u8 = 0x12;
    pub const META_CAST: u8 = 0x13;
    pub const LET_BOOL: u8 = 0x14;
    pub const END_VALUE: u8 = 0x15;
    pub const END: u8 = 0x16;
    pub const ME: u8 = 0x17;
    pub const SKIP: u8 = 0x18;
    pub const CONTEXT: u8 = 0x19;
    pub const FIXED_PLACE: u8 = 0x1A;
    pub const VIRTUAL_CALL: u8 = 0x1B;
    pub const FINAL_CALL: u8 = 0x1C;
    pub const INT: u8 = 0x1D;
    pub const FLOAT: u8 = 0x1E;
    pub const TEXT: u8 = 0x1F;
    pub const OBJECT: u8 = 0x20;
    pub const NAME: u8 = 0x21;
    pub const ROTATOR: u8 = 0x22;
    pub const VECTOR: u8 = 0x23;
    pub const BYTE: u8 = 0x24;
    pub const ZERO: u8 = 0x25;
    pub const ONE: u8 = 0x26;
    pub const TRUE: u8 = 0x27;
    pub const FALSE: u8 = 0x28;
    pub const NATIVE_PARAMETER: u8 = 0x29;
    pub const NO_OBJECT: u8 = 0x2A;
    pub const INT_BYTE: u8 = 0x2C;
    pub const BOOL: u8 = 0x2D;
    pub const CAST: u8 = 0x2E;
    pub const ITERATOR: u8 = 0x2F;
    pub const ITERATOR_POP: u8 = 0x30;
    pub const ITERATOR_NEXT: u8 = 0x31;
    pub const SAME_STRUCT: u8 = 0x32;
    pub const OTHER_STRUCT: u8 = 0x33;
    pub const STRUCT_MEMBER: u8 = 0x35;
    pub const LENGTH: u8 = 0x36;
    pub const GLOBAL_CALL: u8 = 0x37;
    pub const CONVERT: u8 = 0x38;
    pub const INSERT: u8 = 0x39;
    pub const NO_RESULT: u8 = 0x3A;
    pub const SAME_DELEGATE: u8 = 0x3B;
    pub const OTHER_DELEGATE: u8 = 0x3C;
    pub const SAME_FUNCTION: u8 = 0x3D;
    pub const OTHER_FUNCTION: u8 = 0x3E;
    pub const NO_DELEGATE: u8 = 0x3F;
    pub const REMOVE: u8 = 0x40;
    pub const DELEGATE_CALL: u8 = 0x42;
    pub const DELEGATE: u8 = 0x43;
    pub const LET_DELEGATE: u8 = 0x44;
    pub const CHOICE: u8 = 0x45;
    pub const FIND: u8 = 0x46;
    pub const FIND_MEMBER: u8 = 0x47;
    pub const LOCAL_OUT: u8 = 0x48;
    pub const DEFAULT_VALUE: u8 = 0x49;
    pub const LEFT_OUT: u8 = 0x4A;
    pub const INSTANCE_DELEGATE: u8 = 0x4B;
    pub const STRING_REF: u8 = 0x4F;
    pub const INTERFACE_CONTEXT: u8 = 0x51;
    pub const TO_INTERFACE: u8 = 0x52;
    pub const END_OF_SCRIPT: u8 = 0x53;
    pub const ADD: u8 = 0x54;
    pub const ADD_ITEM: u8 = 0x55;
    pub const REMOVE_ITEM: u8 = 0x56;
    pub const INSERT_ITEM: u8 = 0x57;
    pub const WALK: u8 = 0x58;
    pub const SORT: u8 = 0x59;
    /// The third game reads a variable of a common type faster: a float, an
    /// int, a byte, an object, of the function; then of the object.
    pub const FAST_LOCAL: u8 = 0x5B;
    pub const FAST_INSTANCE: u8 = 0x5F;
    pub const IF_LOCAL: u8 = 0x63;
    pub const IF_INSTANCE: u8 = 0x64;
    pub const NUMBERED_CALL: u8 = 0x65;
}

/// A script made ready: its bytes, and how long it is once loaded.
pub struct Script {
    pub bytes: Vec<u8>,
    pub memory: i32,
    /// Where the labels of a state lie.
    pub labels: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Loop {
    Plain,
    Each,
    Switch,
}

struct Nest {
    of: Loop,
    /// Where jumps out of it, and to its next turn, are written.
    breaks: Vec<usize>,
    nexts: Vec<usize>,
    case: Option<usize>,
    value: Option<Type>,
}

/// A length to write once what it measures is there.
#[derive(Clone, Copy)]
struct Gap {
    at: usize,
    start: usize,
}

/// Finds the objects of the package a script points at.
pub struct Finder<'a> {
    pub lib: &'a Library,
    pub package: &'a mut Package,
    classes: HashMap<ClassId, i32>,
    symbols: HashMap<Symbol2, i32>,
    /// Members made blank, as a script points at them before they are written.
    blank: HashSet<i32>,
}

/// What a script points at by number.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Symbol2 {
    Var(VarId),
    Func(FuncId),
    Struct(StructId),
}

impl<'a> Finder<'a> {
    pub fn new(lib: &'a Library, package: &'a mut Package) -> Self {
        Self {
            lib,
            package,
            classes: HashMap::new(),
            symbols: HashMap::new(),
            blank: HashSet::new(),
        }
    }

    /// Makes an object for a member, out of one that was emptied if any.
    pub fn make(&mut self, class: &str, outer: i32, name: &str) -> i32 {
        if !self.blank.is_empty() {
            let path = format!("{}.{name}", self.package.path(outer));
            let known = self.package.find_class(&path, class);
            if let Some(known) = known.filter(|index| self.blank.remove(index)) {
                return known;
            }
        }
        let class = match self.lib.find_class(class) {
            Some(known) => self.class(known),
            None => class_import(self.package, "Core", class),
        };
        let package = &mut *self.package;
        let head = new_head(package);
        let Some(index) = package.take_trash() else {
            return new_export(package, class, outer, name, head);
        };
        let name = package.put_name(&Name::parse(name));
        let export = &mut package.exports[index as usize - 1];
        export.class = class;
        export.superclass = 0;
        export.archetype = 0;
        package.set_data(index, head);
        package.place(index, outer, name);
        index
    }

    /// The object `name` in `outer`. All of a class of this package lies in
    /// it, so one that is not there yet is about to be written.
    fn child(&mut self, outer: i32, name: &str, class: &str) -> i32 {
        let path = format!("{}.{name}", self.package.path(outer));
        if outer <= 0 {
            return entry(self.package, &path, Some(class));
        }
        if let Some(known) = self.package.find_class(&path, class) {
            return known;
        }
        let index = self.make(class, outer, name);
        self.blank.insert(index);
        index
    }

    /// Finds a class: at the top of the package, then by name among what it
    /// points at, then among its own, else it points at it.
    pub fn class(&mut self, id: ClassId) -> i32 {
        if let Some(&known) = self.classes.get(&id) {
            return known;
        }
        let lib = self.lib;
        let class = lib.class(id);
        let package = &mut *self.package;
        let is = |package: &Package, index: i32| package.class_name(index) == "Class";
        let mut found = package
            .find(&class.name)
            .filter(|&index| is(package, index));
        if found.is_none() {
            let name = Name::parse(&class.name);
            let imports = (1..=package.imports.len() as i32).map(|i| -i);
            let exports = 1..=package.exports.len() as i32;
            found = imports
                .chain(exports)
                .find(|&index| package.object_name(index) == name && is(package, index));
        }
        let found = found.unwrap_or_else(|| entry(package, &class.path, Some("Class")));
        self.classes.insert(id, found);
        found
    }

    fn outer(&mut self, outer: Outer) -> i32 {
        match outer {
            Outer::None => 0,
            Outer::Class(id) => self.class(id),
            Outer::Struct(id) => self.structure(id),
            Outer::Func(id) => self.func(id),
            Outer::State(id) => self.state(id),
        }
    }

    fn below(&mut self, outer: Outer, name: &str, class: &str) -> i32 {
        let outer = self.outer(outer);
        self.child(outer, name, class)
    }

    fn known(&mut self, symbol: Symbol2, find: impl FnOnce(&mut Self) -> i32) -> i32 {
        if let Some(&known) = self.symbols.get(&symbol) {
            return known;
        }
        let found = find(self);
        self.symbols.insert(symbol, found);
        found
    }

    pub fn structure(&mut self, id: StructId) -> i32 {
        let known = self.lib.structure(id);
        self.known(Symbol2::Struct(id), |f| {
            f.below(known.outer, &known.name, "ScriptStruct")
        })
    }

    pub fn enumeration(&mut self, id: EnumId) -> i32 {
        let known = self.lib.enumeration(id);
        self.below(known.outer, &known.name, "Enum")
    }

    pub fn state(&mut self, id: StateId) -> i32 {
        let known = self.lib.state(id);
        self.below(Outer::Class(known.outer), &known.name, "State")
    }

    pub fn func(&mut self, id: FuncId) -> i32 {
        let known = self.lib.func(id);
        self.known(Symbol2::Func(id), |f| {
            f.below(known.outer, &known.name, "Function")
        })
    }

    pub fn var(&mut self, id: VarId) -> i32 {
        let known = self.lib.var(id);
        let class = self.lib.property_class(&known.of);
        self.known(Symbol2::Var(id), |f| {
            f.below(known.outer, &known.name, class)
        })
    }

    fn result(&mut self, id: FuncId) -> i32 {
        match self.lib.func(id).result {
            Some(result) => {
                let class = self.lib.property_class(&self.lib.var(result).of);
                let func = self.func(id);
                self.child(func, "ReturnValue", class)
            }
            None => 0,
        }
    }

    /// What a list's variable says of what it holds.
    fn inner(&mut self, var: i32, name: &str, of: &Type) -> i32 {
        let class = match of {
            Type::Array(inner) => self.lib.property_class(inner),
            _ => return 0,
        };
        self.child(var, name, class)
    }
}

pub struct Emitter<'f, 'a, 's> {
    find: &'f mut Finder<'a>,
    source: &'s Source,
    comments: VecDeque<&'s (usize, String)>,
    /// The class whose object the code is in, and the class itself.
    me: i32,
    class: ClassId,
    out: Vec<u8>,
    /// How long the code is so far once it is loaded.
    memory: usize,
    nests: Vec<Nest>,
    /// Whether each context around what is written has one within.
    contexts: Vec<Option<bool>>,
    is_target: bool,
    is_walk: bool,
    walk_gap: Option<Gap>,
    instance: bool,
    labels: Vec<usize>,
    gotos: Vec<(usize, usize)>,
    /// The result asked of the code.
    result: Option<Type>,
    /// The labels each goto of the code names, by its place.
    targets: Vec<usize>,
}

impl<'f, 'a, 's> Emitter<'f, 'a, 's> {
    pub fn new(find: &'f mut Finder<'a>, source: &'s Source, start: usize, class: ClassId) -> Self {
        let first = source.comments.partition_point(|(at, _)| *at <= start);
        let me = find.class(class);
        Self {
            find,
            source,
            comments: source.comments[first..].iter().collect(),
            me,
            class,
            out: Vec::new(),
            memory: 0,
            nests: Vec::new(),
            contexts: vec![None],
            is_target: false,
            is_walk: false,
            walk_gap: None,
            instance: false,
            labels: Vec::new(),
            gotos: Vec::new(),
            result: None,
            targets: Vec::new(),
        }
    }

    fn finish(mut self, labels: u16) -> Result<Script> {
        self.byte(code::END_OF_SCRIPT);
        for (at, label) in std::mem::take(&mut self.gotos) {
            let to = self.labels[self.targets[label]];
            self.patch(at, to);
        }
        if self.memory > usize::from(u16::MAX) {
            return Err("the code is too long: it must be split in more functions".into());
        }
        Ok(Script {
            bytes: self.out,
            memory: self.memory as i32,
            labels,
        })
    }

    /// Writes a function. `defaults`: what each optional parameter stands
    /// for.
    pub fn function(
        mut self,
        id: FuncId,
        code: Option<&super::body::Code>,
        defaults: &[(VarId, Option<Expr>)],
        end: usize,
    ) -> Result<Script> {
        let func = self.lib().func(id).clone();
        self.result = self.lib().result(id).cloned();
        self.prepare(code);
        for (var, value) in defaults {
            match value {
                Some(value) => {
                    self.byte(code::DEFAULT_VALUE);
                    let gap = self.gap();
                    let of = self.lib().var(*var).of.clone();
                    self.converted(&of, value)?;
                    self.byte(code::END_VALUE);
                    self.close(gap);
                }
                None => self.byte(code::NOTHING),
            }
        }
        if func.flags & FUNC_NATIVE != 0 {
            for &var in &func.parameters {
                self.byte(code::NATIVE_PARAMETER);
                self.symbol(Symbol::Var(var))?;
            }
            self.byte(code::NOTHING);
        } else {
            if let Some(code) = code {
                self.block(&code.lines)?;
            }
            self.comments(end);
            self.byte(code::RETURN);
            match func.result {
                Some(result) => {
                    self.byte(code::NO_RESULT);
                    self.symbol(Symbol::Var(result))?;
                }
                None => self.byte(code::NOTHING),
            }
        }
        self.finish(u16::MAX)
    }

    pub fn state(mut self, code: &super::body::Code) -> Result<Script> {
        self.prepare(Some(code));
        self.block(&code.lines)?;
        self.byte(code::STOP);
        let mut table = u16::MAX;
        if !code.labels.is_empty() {
            while !(self.memory + 1).is_multiple_of(4) {
                self.byte(code::NOTHING);
            }
            self.byte(code::LABELS);
            table = u16::try_from(self.memory).map_err(|_| "the code is too long")?;
            for (i, label) in code.labels.iter().enumerate().rev() {
                self.name(label);
                self.int(self.labels[i] as i32);
            }
            self.name("None");
            self.int(i32::from(u16::MAX));
        }
        self.finish(table)
    }

    /// Writes when each variable is sent over the network, and where each
    /// condition starts.
    pub fn replication(
        mut self,
        rules: &[(Expr, Vec<VarId>)],
    ) -> Result<(Script, Vec<(VarId, u16)>)> {
        let mut places = Vec::new();
        for (condition, vars) in rules {
            places.extend(vars.iter().map(|&var| (var, self.memory as u16)));
            self.expr(condition)?;
        }
        Ok((self.finish(u16::MAX)?, places))
    }

    fn prepare(&mut self, code: Option<&super::body::Code>) {
        if let Some(code) = code {
            self.labels = vec![0; code.labels.len()];
            self.targets.clone_from(&code.gotos);
        }
    }

    fn lib(&self) -> &'a Library {
        self.find.lib
    }

    fn third(&self) -> bool {
        self.find.package.game == Game::Le3
    }

    fn fail<T>(&self, at: usize, what: &str) -> Result<T> {
        Err(format!("line {}: {what}", self.source.line(at)))
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.out.extend(bytes);
        self.memory += bytes.len();
    }

    fn byte(&mut self, byte: u8) {
        self.bytes(&[byte]);
    }

    fn short(&mut self, value: usize) {
        self.bytes(&(value as u16).to_le_bytes());
    }

    fn int(&mut self, value: i32) {
        self.bytes(&value.to_le_bytes());
    }

    /// An object takes four bytes here, and eight once it is loaded.
    fn object(&mut self, index: i32) {
        self.int(index);
        self.memory += 4;
    }

    fn name(&mut self, name: &str) {
        for part in self.find.package.put_name(&Name::parse(name)) {
            self.int(part);
        }
    }

    fn gap(&mut self) -> Gap {
        let at = self.out.len();
        self.short(0);
        Gap {
            at,
            start: self.memory,
        }
    }

    fn close(&mut self, gap: Gap) {
        self.patch(gap.at, self.memory - gap.start);
    }

    /// Two bytes to write a place in, later.
    fn hole(&mut self) -> usize {
        let at = self.out.len();
        self.short(0);
        at
    }

    fn patch(&mut self, at: usize, value: usize) {
        self.out[at..at + 2].copy_from_slice(&(value as u16).to_le_bytes());
    }

    fn land(&mut self, at: usize) {
        self.patch(at, self.memory);
    }

    /// Keeps the comments up to `end` in the code, which jumps over them.
    fn comments(&mut self, end: usize) {
        let mut jump = None;
        while let Some((_, text)) = self.comments.front().filter(|(at, _)| *at < end) {
            if jump.is_none() {
                self.byte(code::JUMP);
                jump = Some(self.hole());
            }
            self.byte(code::TEXT);
            self.latin(text);
            self.comments.pop_front();
        }
        if let Some(jump) = jump {
            self.land(jump);
        }
    }

    /// A text, with what is no ASCII lost.
    fn latin(&mut self, text: &str) {
        let units = text.encode_utf16();
        let bytes: Vec<u8> = units
            .map(|unit| if unit < 128 { unit as u8 } else { b'?' })
            .collect();
        self.bytes(&bytes);
        self.byte(0);
    }

    fn block(&mut self, block: &Block) -> Result {
        for line in &block.lines {
            self.line(line)?;
        }
        self.comments(block.end);
        Ok(())
    }

    fn nest(&mut self, of: Loop, value: Option<Type>, block: &Block) -> Result<Nest> {
        self.nests.push(Nest {
            of,
            breaks: Vec::new(),
            nexts: Vec::new(),
            case: None,
            value,
        });
        self.block(block)?;
        self.nests.pop().ok_or_else(|| "a loop is lost".into())
    }

    fn land_all(&mut self, places: Vec<usize>) {
        for place in places {
            self.land(place);
        }
    }

    fn line(&mut self, line: &Stmt) -> Result {
        // A label is a place, not code: a comment before it stays before
        // the next line.
        if let Action::Label(label) = line.node {
            self.labels[label] = self.memory;
            return Ok(());
        }
        let is_case = matches!(line.node, Action::Case(_));
        if !is_case || self.nests.last().is_some_and(|nest| nest.case.is_some()) {
            self.comments(line.start);
        }
        match &line.node {
            Action::Local | Action::Label(_) => {}
            Action::Set(to, value) => {
                let of = self.lib().type_of(to);
                self.byte(match of {
                    Some(Type::Bool) => code::LET_BOOL,
                    Some(Type::Delegate(..)) => code::LET_DELEGATE,
                    _ => code::LET,
                });
                self.target(to)?;
                match of {
                    Some(of) => self.converted(&of, value)?,
                    None => self.expr(value)?,
                }
            }
            Action::Run(expr) => {
                if let Some(result) = self.eaten(expr)? {
                    self.byte(code::EAT_RESULT);
                    self.object(result);
                }
                self.expr(expr)?;
            }
            Action::If(condition, then, other) => {
                let to_else = self.condition(condition)?;
                self.block(then)?;
                match other.as_ref().filter(|other| !other.lines.is_empty()) {
                    Some(other) => {
                        self.byte(code::JUMP);
                        let past = self.hole();
                        self.land(to_else);
                        self.block(other)?;
                        self.land(past);
                    }
                    None => self.land(to_else),
                }
            }
            Action::While(condition, block) => {
                let start = self.memory;
                let end = self.condition(condition)?;
                let nest = self.nest(Loop::Plain, None, block)?;
                self.land_all(nest.nexts);
                self.byte(code::JUMP);
                self.short(start);
                self.land(end);
                self.land_all(nest.breaks);
            }
            Action::For(first, condition, step, block) => {
                if let Some(first) = first {
                    self.line(first)?;
                }
                let start = self.memory;
                let end = self.condition(condition)?;
                let nest = self.nest(Loop::Plain, None, block)?;
                self.land_all(nest.nexts);
                if let Some(step) = step {
                    self.line(step)?;
                }
                self.byte(code::JUMP);
                self.short(start);
                self.land(end);
                self.land_all(nest.breaks);
            }
            Action::DoUntil(condition, block) => {
                let start = self.memory;
                let nest = self.nest(Loop::Plain, None, block)?;
                self.land_all(nest.nexts);
                self.byte(code::JUMP_IF_NOT);
                self.short(start);
                self.expr(condition)?;
                self.land_all(nest.breaks);
            }
            Action::ForEach(walk, block) => {
                let is_list = match &walk.node {
                    Node::Walk(_) => true,
                    Node::Member(member) => matches!(member.inner.node, Node::Walk(_)),
                    _ => false,
                };
                self.byte(if is_list { code::WALK } else { code::ITERATOR });
                self.is_walk = true;
                self.expr(walk)?;
                self.is_walk = false;
                // Kept from a loop before when this one sets none, as the
                // compiler Mod Manager uses keeps it.
                let gap = self.walk_gap;
                let end = self.hole();
                let nest = self.nest(Loop::Each, None, block)?;
                self.byte(code::ITERATOR_NEXT);
                self.land(end);
                self.land_all(nest.breaks);
                self.byte(code::ITERATOR_POP);
                if let Some(gap) = gap {
                    self.close(gap);
                }
            }
            Action::Switch(value, block) => {
                self.byte(code::SWITCH);
                self.result_of(value)?;
                self.expr(value)?;
                let of = self.lib().type_of(value);
                let nest = self.nest(Loop::Switch, of, block)?;
                if let Some(case) = nest.case {
                    self.land(case);
                }
                self.land_all(nest.breaks);
            }
            Action::Case(value) => {
                let nest = self.nests.last_mut().ok_or("a case lies in no switch")?;
                let of = nest.value.clone();
                if let Some(case) = nest.case.take() {
                    self.land(case);
                }
                self.byte(code::CASE);
                let next = self.hole();
                if let Some(nest) = self.nests.last_mut() {
                    nest.case = Some(next);
                }
                match of {
                    Some(of) => self.converted(&of, value)?,
                    None => self.expr(value)?,
                }
            }
            Action::Default => {
                let nest = self.nests.last_mut().ok_or("a case lies in no switch")?;
                if let Some(case) = nest.case.take() {
                    self.land(case);
                }
                self.byte(code::CASE);
                self.short(0xFFFF);
            }
            Action::Break => {
                self.byte(code::JUMP);
                let hole = self.hole();
                let nest = self.nests.last_mut().ok_or("nothing to break")?;
                nest.breaks.push(hole);
            }
            Action::Continue => {
                let at = self.nests.iter().rposition(|nest| nest.of != Loop::Switch);
                let at = at.ok_or("nothing to continue")?;
                let each = self.nests[at].of == Loop::Each;
                if each {
                    self.byte(code::ITERATOR_NEXT);
                }
                self.byte(code::JUMP);
                let hole = self.hole();
                let nest = &mut self.nests[at];
                if each {
                    nest.breaks.push(hole)
                } else {
                    nest.nexts.push(hole)
                }
            }
            Action::Return(value) => {
                let each = self
                    .nests
                    .iter()
                    .filter(|nest| nest.of == Loop::Each)
                    .count();
                for _ in 0..each {
                    self.byte(code::ITERATOR_POP);
                }
                self.byte(code::RETURN);
                match (value, self.result.clone()) {
                    (Some(value), Some(of)) => self.converted(&of, value)?,
                    (Some(value), None) => self.expr(value)?,
                    (None, _) => self.byte(code::NOTHING),
                }
            }
            Action::Stop => self.byte(code::STOP),
            Action::Goto(label) => {
                self.byte(code::JUMP);
                let hole = self.hole();
                self.gotos.push((hole, *label));
            }
            Action::StateGoto(label) => {
                self.byte(code::GOTO_LABEL);
                self.expr(label)?;
            }
            Action::Assert(condition) => {
                self.byte(code::ASSERT);
                self.short(self.source.line(line.start));
                self.byte(0);
                self.expr(condition)?;
            }
        }
        Ok(())
    }

    /// Writes a jump taken when a condition is false, and returns where it
    /// says where to.
    fn condition(&mut self, condition: &Expr) -> Result<usize> {
        if self.third() {
            let lib = self.lib();
            let bool_var = |expr: &Expr| match expr.plain() {
                Some(symbol @ Symbol::Var(var)) if lib.var(var).of == Type::Bool => Some(symbol),
                _ => None,
            };
            let quick = match &condition.node {
                Node::Infix(op, parts) => {
                    let sign = lib.func(lib.operator(*op).func).friendly.as_deref();
                    let of = lib.type_of(&parts[0]).map(|of| lib.kind(&of));
                    match (sign, parts[0].plain(), &parts[1].node) {
                        (Some(sign @ ("==" | "!=")), Some(symbol), Node::None { .. })
                            if of == Some(Kind::Object) && matches!(symbol, Symbol::Var(_)) =>
                        {
                            Some((symbol, sign == "!="))
                        }
                        _ => None,
                    }
                }
                Node::Prefix(op, value)
                    if lib.func(lib.operator(*op).func).friendly.as_deref() == Some("!") =>
                {
                    bool_var(value).map(|symbol| (symbol, false))
                }
                _ => bool_var(condition).map(|symbol| (symbol, true)),
            };
            if let Some((symbol, expected)) = quick {
                let local = matches!(symbol, Symbol::Var(var)
                    if matches!(lib.var(var).outer, Outer::Func(_)));
                self.byte(if local {
                    code::IF_LOCAL
                } else {
                    code::IF_INSTANCE
                });
                self.symbol(symbol)?;
                self.byte(u8::from(expected));
                return Ok(self.hole());
            }
        }
        self.byte(code::JUMP_IF_NOT);
        let hole = self.hole();
        self.expr(condition)?;
        Ok(hole)
    }

    /// The function behind a value.
    fn behind(&self, expr: &Expr) -> Option<FuncId> {
        match &expr.node {
            Node::Call(call) => self.lib().called(call),
            Node::Infix(op, _) | Node::Prefix(op, _) | Node::Postfix(op, _) => {
                Some(self.lib().operator(*op).func)
            }
            Node::Member(member) => self.behind(&member.inner),
            _ => None,
        }
    }

    /// The result to throw away when code runs a function and takes nothing
    /// of it.
    fn eaten(&mut self, expr: &Expr) -> Result<Option<i32>> {
        let mut expr = expr;
        while let Node::Member(member) = &expr.node {
            expr = &member.inner;
        }
        let lib = self.lib();
        if let Node::List(list) = &expr.node {
            if list.op != ListOp::Sort {
                return Ok(None);
            }
            if let Some(func) = self.behind(&list.list) {
                if !lib.frees_result(lib.func(func)) {
                    return Ok(None);
                }
                let of = lib
                    .result(func)
                    .cloned()
                    .ok_or("a function gives nothing to sort")?;
                let result = self.find.result(func);
                return Ok(Some(self.find.inner(result, "ReturnValue", &of)));
            }
            if let Some(Symbol::Var(id)) = list.list.declaration() {
                let var = lib.var(id);
                if var.flags & NEEDS_CONSTRUCTOR != 0 || lib.size(&var.of) > 64 {
                    let index = self.find.var(id);
                    return Ok(Some(self.find.inner(index, &var.name, &var.of)));
                }
            }
            return self.fail(expr.start, "nothing says what the list holds");
        }
        let func = match &expr.node {
            Node::Member(_) => None,
            _ => self.behind(expr),
        };
        let func = func.filter(|&func| lib.frees_result(lib.func(func)));
        Ok(func.map(|func| self.find.result(func)))
    }

    fn converted(&mut self, to: &Type, expr: &Expr) -> Result {
        let expr = self.lib().convert(to, expr.clone());
        self.expr(&expr)
    }

    fn target(&mut self, expr: &Expr) -> Result {
        self.is_target = true;
        self.expr(expr)?;
        self.is_target = false;
        Ok(())
    }

    fn apart(&mut self, expr: &Expr) -> Result {
        self.contexts.push(None);
        self.expr(expr)?;
        self.contexts.pop();
        Ok(())
    }

    fn symbol(&mut self, symbol: Symbol) -> Result {
        let index = match symbol {
            Symbol::Var(var) => self.find.var(var),
            Symbol::Func(func) => self.find.func(func),
            _ => return Err("a name stands for nothing here".into()),
        };
        self.object(index);
        Ok(())
    }

    fn native(&mut self, number: u16) {
        if number < 256 {
            self.byte(number as u8);
        } else {
            let first = if self.third() { 0x70 } else { 0x60 };
            self.byte(first + (number / 256) as u8);
            self.byte((number % 256) as u8);
        }
    }

    fn expr(&mut self, expr: &Expr) -> Result {
        match &expr.node {
            Node::Bool(value) => self.byte(if *value { code::TRUE } else { code::FALSE }),
            Node::Float(value) => {
                self.byte(code::FLOAT);
                self.bytes(&value.to_le_bytes());
            }
            Node::Int(value, number) => {
                let Ok(value) = i32::try_from(*value) else {
                    return self.fail(expr.start, &format!("{value} is too large"));
                };
                match value {
                    0..=264 if *number != Number::Int => {
                        self.byte(code::BYTE);
                        self.byte(value as u8);
                    }
                    0 => self.byte(code::ZERO),
                    1 => self.byte(code::ONE),
                    2..=255 => {
                        self.byte(code::INT_BYTE);
                        self.byte(value as u8);
                    }
                    _ => {
                        self.byte(code::INT);
                        self.int(value);
                    }
                }
            }
            Node::Text(text) => {
                self.byte(code::TEXT);
                self.latin(text);
            }
            Node::Name(name) => {
                self.byte(code::NAME);
                self.name(name);
            }
            Node::StringRef(value) => {
                self.byte(code::STRING_REF);
                self.int(*value);
            }
            Node::Vector(parts) => {
                self.byte(code::VECTOR);
                for part in parts {
                    self.bytes(&part.to_le_bytes());
                }
            }
            Node::Rotator(parts) => {
                self.byte(code::ROTATOR);
                for &part in parts {
                    self.int(part);
                }
            }
            Node::None { delegate: false } => self.byte(code::NO_OBJECT),
            Node::None { .. } if self.instance => self.byte(code::NO_DELEGATE),
            Node::None { .. } => {
                self.byte(code::DELEGATE);
                self.name("None");
                self.object(0);
            }
            Node::Object(path, of) => {
                self.byte(code::OBJECT);
                let index = self.literal_object(path, of, expr.start)?;
                self.object(index);
            }
            Node::Me(_) => self.byte(code::ME),
            Node::Symbol {
                symbol, default, ..
            } => self.named(*symbol, *default)?,
            Node::Member(member) => self.member(member)?,
            Node::Index(parts) => {
                let list = matches!(self.lib().type_of(&parts[0]), Some(Type::Array(_)));
                self.byte(if list {
                    code::LIST_PLACE
                } else {
                    code::FIXED_PLACE
                });
                self.apart(&parts[1])?;
                self.expr(&parts[0])?;
            }
            Node::Call(call) => self.call(call, expr.start)?,
            Node::Infix(op, parts) => self.infix(*op, parts)?,
            Node::Prefix(op, value) | Node::Postfix(op, value) => {
                let func = self.lib().operator(*op).func;
                let gap = self.operator(func)?;
                let parameter = self.lib().func(func).parameters[0];
                self.operand(parameter, value, None)?;
                self.byte(code::END);
                if let Some(gap) = gap {
                    self.close(gap);
                }
            }
            Node::SameStruct(of, equal, parts) => {
                self.byte(if *equal {
                    code::SAME_STRUCT
                } else {
                    code::OTHER_STRUCT
                });
                let index = self.find.structure(*of);
                self.object(index);
                self.expr(&parts[0])?;
                self.expr(&parts[1])?;
            }
            Node::SameDelegate(equal, parts) => {
                let function =
                    matches!(self.lib().type_of(&parts[1]), Some(Type::Delegate(_, true)));
                self.instance = true;
                self.byte(match (function, equal) {
                    (true, true) => code::SAME_FUNCTION,
                    (true, false) => code::OTHER_FUNCTION,
                    (false, true) => code::SAME_DELEGATE,
                    (false, false) => code::OTHER_DELEGATE,
                });
                self.expr(&parts[0])?;
                self.expr(&parts[1])?;
                self.byte(code::END);
                self.instance = false;
            }
            Node::New(new) => {
                self.byte(code::NEW);
                let parts = [
                    &new.outer,
                    &new.name,
                    &new.flags,
                    &Some(new.class.clone()),
                    &new.template,
                ];
                for part in parts {
                    match part {
                        Some(part) => self.expr(part)?,
                        None => self.byte(code::NOTHING),
                    }
                }
            }
            Node::Choice(parts, _) => {
                self.byte(code::CHOICE);
                self.expr(&parts[0])?;
                for part in &parts[1..] {
                    let gap = self.gap();
                    self.expr(part)?;
                    self.close(gap);
                }
            }
            Node::Cast(to, value) => {
                let (code, class) = match to {
                    Type::ClassOf(class) => (code::META_CAST, *class),
                    Type::Class(class) => (code::CAST, *class),
                    _ => return self.fail(expr.start, "a cast goes to no class"),
                };
                self.byte(code);
                let index = self.find.class(class);
                self.object(index);
                self.expr(value)?;
            }
            Node::Convert(0x46, Type::Class(class), value) => {
                self.byte(code::TO_INTERFACE);
                let index = self.find.class(*class);
                self.object(index);
                self.expr(value)?;
            }
            Node::Convert(cast, _, value) => {
                self.byte(code::CONVERT);
                self.byte(*cast);
                self.expr(value)?;
            }
            Node::List(list) => self.list(list)?,
            Node::Walk(parts) => {
                self.expr(&parts.0)?;
                self.contexts.push(None);
                self.expr(&parts.1)?;
                match &parts.2 {
                    Some(index) => {
                        self.byte(1);
                        self.expr(index)?;
                    }
                    None => {
                        self.byte(0);
                        self.byte(code::LEFT_OUT);
                    }
                }
                self.contexts.pop();
            }
        }
        Ok(())
    }

    fn literal_object(&mut self, path: &str, of: &Type, at: usize) -> Result<i32> {
        let class = match of {
            Type::ClassOf(class) => return Ok(self.find.class(*class)),
            Type::Class(class) => &*self.lib().class(*class).name,
            _ => return self.fail(at, "an object is of no class"),
        };
        let package = &*self.find.package;
        let near = format!("{}.{path}", package.path(self.me));
        let found = package
            .find_class(&near, class)
            .or_else(|| package.find_class(path, class));
        match found {
            Some(found) => Ok(found),
            None => self.fail(at, &format!("the package holds no {class} {path}")),
        }
    }

    fn named(&mut self, symbol: Symbol, default: bool) -> Result {
        let var = match symbol {
            Symbol::Value(_, value) => {
                self.byte(code::BYTE);
                self.byte(value);
                return Ok(());
            }
            Symbol::Func(id) => {
                let func = self.lib().func(id);
                self.byte(if self.instance {
                    code::INSTANCE_DELEGATE
                } else {
                    code::DELEGATE
                });
                self.name(&func.name);
                if !self.instance {
                    let index = if func.flags & super::library::flags::DELEGATE != 0 {
                        let name = format!("__{}__Delegate", func.name);
                        self.find.below(func.outer, &name, "DelegateProperty")
                    } else {
                        0
                    };
                    self.object(index);
                }
                return Ok(());
            }
            Symbol::Var(var) => var,
            _ => return Err("a name stands for no value".into()),
        };
        let known = self.lib().var(var);
        if known.of == Type::Bool {
            self.byte(code::BOOL);
        }
        let fast = match &known.of {
            _ if !self.third() => None,
            Type::Fixed(..) => None,
            of => match self.lib().kind(of) {
                Kind::Float => Some(0),
                Kind::Int => Some(1),
                Kind::Byte => Some(2),
                Kind::Object => Some(3),
                _ => None,
            },
        };
        self.byte(match known.outer {
            _ if default => code::DEFAULT,
            Outer::Func(_) if known.flags & OUT != 0 => code::LOCAL_OUT,
            Outer::Func(_) => fast.map_or(code::LOCAL, |fast| code::FAST_LOCAL + fast),
            _ => fast.map_or(code::INSTANCE, |fast| code::FAST_INSTANCE + fast),
        });
        self.symbol(symbol)
    }

    fn member(&mut self, member: &Member) -> Result {
        let walk = std::mem::take(&mut self.is_walk);
        let lib = self.lib();
        if member.structure {
            let Some(Symbol::Var(var)) = member.inner.declaration() else {
                return self.fail(member.inner.start, "a struct holds variables only");
            };
            if member.inner.plain().is_some() && lib.var(var).of == Type::Bool {
                self.byte(code::BOOL);
            }
            self.byte(code::STRUCT_MEMBER);
            self.symbol(Symbol::Var(var))?;
            let of = match lib.type_of(&member.of) {
                Some(Type::Struct(id)) => id,
                _ => return self.fail(member.of.start, "this is no struct"),
            };
            let index = self.find.structure(of);
            self.object(index);
            let copied = is_copied(&member.of);
            self.byte(u8::from(copied));
            let inner = matches!(&member.of.node, Node::Member(of) if of.structure);
            self.byte(u8::from(self.is_target && !inner));
            return self.expr(&member.of);
        }
        self.byte(if member.class {
            code::CLASS_CONTEXT
        } else {
            code::CONTEXT
        });
        if lib
            .type_of(&member.of)
            .is_some_and(|of| lib.kind(&of) == Kind::Interface)
        {
            self.byte(code::INTERFACE_CONTEXT);
        }
        if let Some(Some(nested)) = self.contexts.last_mut() {
            *nested = true;
        }
        self.contexts.push(Some(false));
        self.expr(&member.of)?;
        self.contexts.pop();
        let gap = self.gap();
        self.result_of(&member.inner)?;
        let gap = Gap {
            start: self.memory,
            ..gap
        };
        self.expr(&member.inner)?;
        if walk {
            self.walk_gap = Some(gap);
        } else {
            self.close(gap);
        }
        Ok(())
    }

    /// Says what a value is made of: what the engine clears when there is no
    /// object to take it from.
    fn result_of(&mut self, expr: &Expr) -> Result {
        if let Some(func) = self.behind(expr) {
            let result = self.find.result(func);
            self.object(result);
            self.byte(0);
            return Ok(());
        }
        let kind = |kind: Kind| kind as u8;
        match &expr.node {
            Node::Convert(_, to, _) => {
                self.object(0);
                self.byte(kind(self.lib().kind(to)));
            }
            _ if matches!(expr.declaration(), Some(Symbol::Func(_))) => {
                self.object(0);
                self.byte(kind(Kind::Delegate));
            }
            Node::List(list) if list.op != ListOp::Sort => {
                self.object(0);
                self.byte(kind(Kind::Int));
            }
            Node::Walk(_) => {
                self.object(0);
                let is_int = self.lib().type_of(expr) == Some(Type::Int);
                self.byte(if is_int { kind(Kind::Int) } else { 0 });
            }
            _ => {
                let mut at = expr;
                let var = loop {
                    match &at.node {
                        Node::Index(parts) => at = &parts[0],
                        Node::Member(member) => at = &member.inner,
                        Node::Symbol {
                            symbol: symbol @ Symbol::Var(_),
                            ..
                        } => break *symbol,
                        _ => return self.fail(expr.start, "this can only follow a variable"),
                    }
                };
                self.symbol(var)?;
                self.byte(0);
            }
        }
        Ok(())
    }

    fn call(&mut self, call: &Call, at: usize) -> Result {
        let lib = self.lib();
        let id = lib.called(call).ok_or("a call runs no function")?;
        let func = lib.func(id);
        if call.delegate {
            let Some(Symbol::Var(var)) = call.function.declaration() else {
                return self.fail(at, "a call runs no function");
            };
            self.byte(code::DELEGATE_CALL);
            self.byte(u8::from(matches!(lib.var(var).outer, Outer::Func(_))));
            self.symbol(Symbol::Var(var))?;
            self.name(&func.name);
        } else {
            let (global, up) = match call.function.node {
                Node::Symbol { global, up, .. } => (global, up),
                _ => (false, false),
            };
            let in_state = matches!(func.outer, Outer::State(_));
            if func.native > 0 {
                self.native(func.native);
            } else if global {
                self.byte(code::GLOBAL_CALL);
                self.name(&func.name);
            } else if func.flags & FINAL != 0 || up {
                self.byte(code::FINAL_CALL);
                let index = self.find.func(id);
                self.object(index);
            } else if !self.third() || call.interface || in_state {
                self.byte(code::VIRTUAL_CALL);
                self.name(&func.name);
            } else {
                self.byte(code::NUMBERED_CALL);
                self.name(&func.name);
                let class = lib
                    .class_of(func.outer)
                    .ok_or("a function lies in no class")?;
                let table = &lib.class(class).table;
                let Some(number) = table.iter().position(|name| *name == func.name) else {
                    let what = format!("{} has no function {}", lib.class(class).name, func.name);
                    return self.fail(at, &what);
                };
                self.short(number);
            }
        }
        self.contexts.push(None);
        for (argument, &parameter) in call.arguments.iter().zip(&func.parameters) {
            match argument {
                Some(argument) => self.operand(parameter, argument, None)?,
                None => self.byte(code::LEFT_OUT),
            }
        }
        self.byte(code::END);
        self.contexts.pop();
        Ok(())
    }

    /// Writes what a parameter takes. `of`: its type, when it is not the
    /// parameter's.
    fn operand(&mut self, parameter: VarId, value: &Expr, of: Option<&Type>) -> Result {
        let lib = self.lib();
        let var = lib.var(parameter);
        if var.flags & OUT != 0 {
            self.is_target = true;
        }
        let interface = |of: &Type| matches!(of, Type::Class(id) if lib.class(*id).interface);
        // An operator on interfaces takes whatever it is given.
        let given = if interface(&var.of) && of.is_none() {
            lib.type_of(value)
        } else {
            None
        };
        let of = of.or(given.as_ref()).unwrap_or(&var.of);
        self.converted(of, value)?;
        self.is_target = false;
        Ok(())
    }

    /// Starts an operator. One of another class's goes through that class.
    fn operator(&mut self, id: FuncId) -> Result<Option<Gap>> {
        let func = self.lib().func(id);
        if func.native > 0 {
            self.native(func.native);
            return Ok(None);
        }
        let mut gap = None;
        if let Outer::Class(class) = func.outer
            && !self.lib().is_a(self.class, class)
        {
            self.byte(code::CLASS_CONTEXT);
            self.byte(code::OBJECT);
            let index = self.find.class(class);
            self.object(index);
            let hole = self.gap();
            let result = self.find.result(id);
            self.object(result);
            self.byte(0);
            gap = Some(Gap {
                start: self.memory,
                ..hole
            });
        }
        self.byte(code::FINAL_CALL);
        let index = self.find.func(id);
        self.object(index);
        Ok(gap)
    }

    fn infix(&mut self, op: OpId, parts: &[Expr; 2]) -> Result {
        let lib = self.lib();
        let id = lib.operator(op).func;
        let mut gap = self.operator(id)?;
        let func = lib.func(id);
        let (x, y) = (func.parameters[0], func.parameters[1]);
        let mut of = None;
        if matches!(&lib.var(x).of, Type::Class(id) if lib.class(*id).interface) {
            of = lib.type_of(&parts[0]).or_else(|| lib.type_of(&parts[1]));
        }
        self.operand(x, &parts[0], of.as_ref())?;
        if lib.var(y).flags & super::library::flags::SKIP != 0 {
            self.byte(code::SKIP);
            gap = Some(self.gap());
        }
        self.operand(y, &parts[1], of.as_ref())?;
        self.byte(code::END);
        if let Some(gap) = gap {
            self.close(gap);
        }
        Ok(())
    }

    fn list(&mut self, list: &List) -> Result {
        use ListOp::*;
        self.byte(match list.op {
            Length => code::LENGTH,
            Add => code::ADD,
            AddItem => code::ADD_ITEM,
            Insert => code::INSERT,
            InsertItem => code::INSERT_ITEM,
            Remove => code::REMOVE,
            RemoveItem => code::REMOVE_ITEM,
            Find => code::FIND,
            FindMember => code::FIND_MEMBER,
            Sort => code::SORT,
        });
        self.expr(&list.list)?;
        if list.op == Length {
            return Ok(());
        }
        let gap = match list.op {
            Add | Insert | Remove => None,
            _ => Some(self.gap()),
        };
        for argument in &list.arguments {
            self.expr(argument)?;
        }
        self.byte(code::END);
        if let Some(gap) = gap {
            self.close(gap);
        }
        Ok(())
    }
}

/// Whether a struct is made on the spot, so that its member is taken from a
/// copy.
fn is_copied(of: &Expr) -> bool {
    match &of.node {
        Node::Call(_)
        | Node::Vector(_)
        | Node::Rotator(_)
        | Node::Infix(..)
        | Node::Prefix(..)
        | Node::Postfix(..)
        | Node::Convert(..) => true,
        Node::Member(member) => {
            let mut member = member;
            loop {
                if matches!(member.inner.node, Node::Call(_)) {
                    return true;
                }
                match &member.of.node {
                    Node::Member(outer) => member = outer,
                    _ => return false,
                }
            }
        }
        _ => false,
    }
}
