//! Reads the code of a function or a state, and finds what each name stands
//! for. It takes and refuses what the compiler Mod Manager uses does.

use std::rc::Rc;

use super::Result;
use super::lex::{Kind as Tok, Source, Token};
use super::library::{AFTER, BEFORE, BETWEEN, Library, Var, flags::*};
use super::outline::{Cursor, Scope};
use super::tree::*;

/// One of the engine's casts: its number, whether it goes without saying,
/// and whether it loses something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cast {
    pub code: u8,
    pub implicit: bool,
    pub lossy: bool,
}

const OBJECT_TO_INTERFACE: u8 = 0x46;

impl Library {
    /// The cast that makes a `from` a `to`.
    pub fn cast(&self, to: &Type, from: Option<&Type>) -> Option<Cast> {
        use Kind::*;
        let to = self.kind(to);
        let Some(from) = from else {
            return match to {
                Object | Delegate => Some(Cast {
                    code: 0,
                    implicit: true,
                    lossy: false,
                }),
                Text => Some(Cast {
                    code: 0x56,
                    implicit: false,
                    lossy: false,
                }),
                _ => Option::None,
            };
        };
        let (code, implicit, lossy) = match (to, self.kind(from)) {
            (Byte, Int) => (0x3D, true, true),
            (Byte, Bool) => (0x40, false, false),
            (Byte, Float) => (0x43, true, true),
            (Byte, Text) => (0x49, false, false),
            (Int, Byte) => (0x3A, true, false),
            (Int, Bool) => (0x41, false, false),
            (Int, Float) => (0x44, true, true),
            (Int, Text) => (0x4A, false, false),
            (Int, StringRef) => (0x5B, false, false),
            (Bool, Byte) => (0x3B, false, false),
            (Bool, Int) => (0x3E, false, false),
            (Bool, Float) => (0x45, false, false),
            (Bool, Object) => (0x47, false, false),
            (Bool, Name) => (0x48, false, false),
            (Bool, Interface) => (0x38, false, false),
            (Bool, Vector) => (0x4F, false, false),
            (Bool, Rotator) => (0x51, false, false),
            (Bool, Text) => (0x4B, false, false),
            (Float, Byte) => (0x3C, true, false),
            (Float, Int) => (0x3F, true, false),
            (Float, Bool) => (0x42, false, false),
            (Float, Text) => (0x4C, false, false),
            (Object, Interface) => (0x36, true, false),
            (Name, Text) => (0x60, false, false),
            (Interface, Object) => (OBJECT_TO_INTERFACE, true, false),
            (Vector, Rotator) => (0x39, false, false),
            (Vector, Text) => (0x4D, false, false),
            (Rotator, Vector) => (0x50, false, false),
            (Rotator, Text) => (0x4E, false, false),
            (Text, Byte) => (0x52, false, false),
            (Text, Int) => (0x53, false, false),
            (Text, Bool) => (0x54, false, false),
            (Text, Float) => (0x55, false, false),
            (Text, Object) => (0x56, false, false),
            (Text, Name) => (0x57, false, false),
            (Text, Delegate) => (0x5A, false, false),
            (Text, Interface) => (0x37, false, false),
            (Text, Vector) => (0x58, false, false),
            (Text, Rotator) => (0x59, false, false),
            (Text, StringRef) => (0x5C, false, false),
            (StringRef, Int) => (0x5D, false, false),
            _ => return Option::None,
        };
        Some(Cast {
            code,
            implicit,
            lossy,
        })
    }

    /// What it costs to pass a value as an operator's operand.
    fn cost(&self, to: VarId, from: Option<&Type>) -> u32 {
        let var = self.var(to);
        let to = &var.of;
        if from.is_some_and(|from| to.is(from)) {
            return 0;
        }
        let kinds = (self.kind(to), from.map(|from| self.kind(from)));
        if matches!(
            kinds,
            (Kind::Vector, Some(Kind::Vector)) | (Kind::Rotator, Some(Kind::Rotator))
        ) {
            return 0;
        }
        if let Type::Class(class) = to {
            let class_of = matches!(from, Some(Type::ClassOf(_))) && !self.class(*class).interface;
            if from.is_none() || class_of {
                return 0;
            }
        }
        if matches!(to, Type::Delegate(..)) && from.is_none() {
            return 0;
        }
        if var.flags & OUT != 0 {
            return u32::MAX;
        }
        if let (Type::Class(to), Some(Type::Class(from))) = (to, from) {
            if !self.class(*to).name.eq_ignore_ascii_case("Interface") {
                return 2;
            }
            if self.is_named(*from, "Interface") {
                return 1;
            }
        }
        let cast = self.cast(to, from);
        let cast = cast.filter(|cast| var.flags & COERCE != 0 || cast.implicit);
        let Some(cast) = cast else { return u32::MAX };
        if cast.lossy {
            return 104;
        }
        if matches!((to, kinds.1), (Type::Float, Some(Kind::Int | Kind::Byte))) {
            103
        } else {
            101
        }
    }

    /// Whether a value of type `from` can be given where a `to` is asked.
    pub fn accepts(&self, to: &Type, from: Option<&Type>, coerce: bool) -> bool {
        match (to, from) {
            (Type::Array(a), Some(Type::Array(b))) => return self.accepts(a, Some(b), false),
            (Type::Fixed(a, n), Some(Type::Fixed(b, m))) => {
                return n == m && self.accepts(a, Some(b), false);
            }
            (Type::Array(_) | Type::Fixed(..), _) | (_, Some(Type::Array(_) | Type::Fixed(..))) => {
                return false;
            }
            (Type::ClassOf(a), Some(Type::ClassOf(b))) => return self.is_a(*b, *a),
            (Type::Delegate(..), Some(Type::Delegate(..))) => return true,
            (Type::Class(a), Some(Type::Class(b))) => {
                if self.is_a(*b, *a) {
                    return true;
                }
                if self.class(*b).interface {
                    return self.implements(*a, *b);
                }
                if self.class(*a).interface {
                    return self.implements(*b, *a);
                }
                return self.is_a(*a, *b);
            }
            (Type::Class(a), Some(Type::ClassOf(_)))
                if self.class(*a).name.eq_ignore_ascii_case("Object") =>
            {
                return true;
            }
            (Type::Class(_), None) => return true,
            _ => {}
        }
        if let Some(from) = from {
            let bytes = self.kind(to) == Kind::Byte && self.kind(from) == Kind::Byte;
            if bytes
                || self
                    .bare_name(to)
                    .eq_ignore_ascii_case(&self.bare_name(from))
            {
                return true;
            }
        }
        self.cast(to, from)
            .is_some_and(|cast| coerce || cast.implicit)
    }

    /// The type of a value; none for no object, and for what gives nothing.
    pub fn type_of(&self, expr: &Expr) -> Option<Type> {
        Some(match &expr.node {
            Node::Int(_, Number::Int) => Type::Int,
            Node::Int(_, Number::Byte) => Type::Byte,
            Node::Float(_) => Type::Float,
            Node::Bool(_) | Node::SameStruct(..) | Node::SameDelegate(..) => Type::Bool,
            Node::Text(_) => Type::Str,
            Node::Name(_) => Type::Name,
            Node::StringRef(_) => Type::StringRef,
            Node::Vector(_) => Type::Vector,
            Node::Rotator(_) => Type::Rotator,
            Node::None { .. } => return None,
            Node::Object(_, of) => of.clone(),
            Node::Me(class) => Type::Class(*class),
            Node::Symbol { symbol, .. } => match symbol {
                Symbol::Var(id) => self.var(*id).of.clone(),
                Symbol::Func(id) => Type::Delegate(*id, true),
                Symbol::Value(id, _) => Type::Enum(*id),
                Symbol::Const(id) => return self.type_of(&self.constant(*id).value),
                Symbol::State(_) => return None,
            },
            Node::Member(member) => return self.type_of(&member.inner),
            Node::Index(parts) => match self.type_of(&parts[0])? {
                Type::Array(inner) | Type::Fixed(inner, _) => (*inner).clone(),
                _ => return None,
            },
            Node::Call(call) => return self.call_result(call),
            Node::Infix(op, _) | Node::Prefix(op, _) | Node::Postfix(op, _) => {
                return self.result(self.operator(*op).func).cloned();
            }
            Node::New(new) => match self.type_of(&new.class)? {
                Type::ClassOf(class) => Type::Class(class),
                _ => return None,
            },
            Node::Choice(parts, of) => {
                let own = || self.type_of(&parts[1]).or_else(|| self.type_of(&parts[2]));
                return of.clone().or_else(own);
            }
            Node::Cast(of, _) | Node::Convert(_, of, _) => of.clone(),
            Node::List(_) => Type::Int,
            Node::Walk(parts) => match self.type_of(&parts.0)? {
                Type::Array(inner) => (*inner).clone(),
                _ => return None,
            },
        })
    }

    fn call_result(&self, call: &Call) -> Option<Type> {
        let func = self.called(call)?;
        let result = self.func(func).result?;
        let var = self.var(result);
        if var.flags & COERCE != 0 && var.of != Type::Str {
            let first = call.arguments.first()?.as_ref()?;
            if let Some(Type::ClassOf(class)) = self.type_of(first) {
                return Some(Type::Class(class));
            }
        }
        Some(var.of.clone())
    }

    /// The function a call runs, or a delegate's own.
    pub fn called(&self, call: &Call) -> Option<FuncId> {
        match call.function.declaration()? {
            Symbol::Func(func) => Some(func),
            Symbol::Var(var) => match &self.var(var).of {
                Type::Delegate(func, _) => Some(*func),
                _ => None,
            },
            _ => None,
        }
    }

    /// Casts a value to the type asked of it, where that goes without
    /// saying.
    pub fn convert(&self, to: &Type, mut expr: Expr) -> Expr {
        let kind = self.kind(to);
        if let Node::None { delegate } = &mut expr.node {
            if kind == Kind::Delegate {
                *delegate = true;
            } else if kind == Kind::Interface {
                let (start, end) = (expr.start, expr.end);
                let node = Node::Convert(OBJECT_TO_INTERFACE, to.clone(), Box::new(expr));
                return Expr::new(node, start, end);
            }
        }
        let Some(from) = self.type_of(&expr).filter(|from| self.kind(from) != kind) else {
            return expr;
        };
        let cast = self.cast(to, Some(&from));
        let code = cast.map_or(0, |cast| cast.code);
        match (&mut expr.node, code) {
            (Node::Int(_, number), 0x3A) => *number = Number::Int,
            (Node::Int(value, number), 0x3D) => {
                *number = Number::Byte;
                *value &= 0xFF;
            }
            (&mut Node::Int(value, _), 0x3F | 0x3C) => expr.node = Node::Float(value as f32),
            (&mut Node::Float(value), 0x43) => expr.node = Node::Int(value as i64, Number::Byte),
            (&mut Node::Float(value), 0x44) => expr.node = Node::Int(value as i64, Number::Int),
            (Node::Choice(parts, _), _) => {
                for part in &mut parts[1..] {
                    let blank = Expr::new(Node::Bool(false), 0, 0);
                    let whole = std::mem::replace(part, blank);
                    *part = self.convert(to, whole);
                }
            }
            (_, 0) => {}
            _ => {
                let (start, end) = (expr.start, expr.end);
                return Expr::new(Node::Convert(code, to.clone(), Box::new(expr)), start, end);
            }
        }
        expr
    }
}

pub struct Code {
    pub lines: Block,
    /// The names of its labels, in order.
    pub labels: Vec<String>,
    /// The label each goto names, by its place.
    pub gotos: Vec<usize>,
}

pub struct Body<'a, 's> {
    pub lib: &'a mut Library,
    c: Cursor<'s>,
    /// The function or the state whose code it is.
    owner: Outer,
    me: ClassId,
    /// Where names are looked up, innermost last; and whether that is a
    /// struct.
    scopes: Vec<(Outer, bool)>,
    is_static: bool,
    loops: u32,
    switches: Vec<Option<Type>>,
    each: u32,
    in_iterator: bool,
    in_new: bool,
    labels: Vec<(String, u32)>,
    gotos: Vec<(String, u32, usize)>,
    /// Which `foreach` the code lies in: one more for each that was opened.
    nests: Vec<u32>,
    opened: u32,
    retried: bool,
}

type Read<T> = Result<Option<T>>;

impl<'a, 's> Body<'a, 's> {
    pub fn new(
        lib: &'a mut Library,
        source: &'s Source,
        scope: &Scope,
        owner: Outer,
    ) -> Result<Self> {
        let me = lib.class_of(owner).ok_or("code lies in no class")?;
        let is_static = matches!(owner, Outer::Func(id) if lib.func(id).flags & STATIC != 0);
        Ok(Self {
            lib,
            c: Cursor::new(source, scope.tokens.clone()),
            owner,
            me,
            scopes: vec![(owner, false)],
            is_static,
            loops: 0,
            switches: Vec::new(),
            each: 0,
            in_iterator: false,
            in_new: false,
            labels: Vec::new(),
            gotos: Vec::new(),
            nests: vec![0],
            opened: 0,
            retried: false,
        })
    }

    /// Reads all the code.
    pub fn read(mut self, scope: &Scope) -> Result<Code> {
        let mut lines = self.block(false, matches!(self.owner, Outer::Func(_)))?;
        lines.start = scope.start;
        lines.end = scope.end;
        if !self.c.at_end() {
            return self
                .c
                .fail(self.c.place(), "the code goes on after its end");
        }
        let mut gotos = Vec::new();
        for (name, nest, at) in &self.gotos {
            let same =
                |(label, there): &(String, u32)| label.eq_ignore_ascii_case(name) && there == nest;
            let Some(label) = self.labels.iter().position(same) else {
                return self.c.fail(*at, &format!("no label {name} is in reach"));
            };
            gotos.push(label);
        }
        let labels = self.labels.into_iter().map(|(name, _)| name).collect();
        Ok(Code {
            lines,
            labels,
            gotos,
        })
    }

    /// Reads the value an optional parameter stands for.
    pub fn default(mut self) -> Result<Expr> {
        match self.expression()? {
            Some(expr) => Ok(expr),
            None => self.c.fail(self.c.place(), "a value is missing"),
        }
    }

    /// Reads the conditions a class sends its variables under, and the
    /// variables of each.
    pub fn replication(mut self) -> Result<Vec<(Expr, Vec<VarId>)>> {
        let mut rules = Vec::new();
        while self.c.take_word("if") {
            let condition = self.condition()?;
            let mut vars = Vec::new();
            loop {
                let name = self.c.need_word("the variable's name")?;
                let var = self.lib.class_var(self.me, &name.text);
                let own = var.filter(|&var| self.lib.var(var).outer == Outer::Class(self.me));
                let Some(var) = own else {
                    let what = format!("the class has no variable {} of its own", name.text);
                    return self.c.fail(name.start, &what);
                };
                self.lib.vars[var.0 as usize].flags |= NET;
                vars.push(var);
                if self.c.take_sign(";") {
                    break;
                }
                self.c.need_sign(",")?;
            }
            rules.push((condition, vars));
        }
        Ok(rules)
    }

    fn show(&self, of: Option<&Type>) -> String {
        self.lib.shown(of)
    }

    fn of(&self, expr: &Expr) -> Option<Type> {
        self.lib.type_of(expr)
    }

    fn block(&mut self, brackets: bool, function: bool) -> Result<Block> {
        if brackets {
            self.c.need_sign("{")?;
        }
        let mut lines: Vec<Stmt> = Vec::new();
        let start = self.c.place();
        while let Some(line) = self.line_or_local()? {
            let alone = matches!(
                line.node,
                Action::While(..)
                    | Action::For(..)
                    | Action::ForEach(..)
                    | Action::If(..)
                    | Action::Switch(..)
                    | Action::Case(_)
                    | Action::Default
                    | Action::Label(_)
            );
            if !alone && !self.c.take_sign(";") {
                return self.c.fail(line.end, "a ; is missing");
            }
            if matches!(line.node, Action::Local) {
                if !lines.is_empty() || !function {
                    return self
                        .c
                        .fail(line.start, "variables come first in a function");
                }
            } else {
                lines.push(line);
            }
            if self.c.at_end() {
                break;
            }
        }
        let end = self.c.place();
        if brackets {
            self.c.need_sign("}")?;
        }
        Ok(Block { lines, start, end })
    }

    fn block_or_line(&mut self) -> Result<Block> {
        match self.line()? {
            Some(line) => {
                let (start, end) = (line.start, line.end);
                Ok(Block {
                    lines: vec![line],
                    start,
                    end,
                })
            }
            None => self.block(true, false),
        }
    }

    fn line_or_local(&mut self) -> Read<Stmt> {
        loop {
            let line = if self.c.is_word("local") {
                self.local()?
            } else {
                self.line()?
            };
            if line.is_some() {
                self.retried = false;
                return Ok(line);
            }
            if self.c.is_sign("}") || !self.skip() {
                return Ok(None);
            }
        }
    }

    /// Goes past what starts nothing, up to the next line of code. The
    /// compiler Mod Manager uses says nothing of it either.
    fn skip(&mut self) -> bool {
        if self.retried {
            self.c.at += 1;
        }
        self.retried = true;
        let line = |c: &Cursor<'_>, at: usize| c.source.line(at);
        let mut last = if self.c.at == 0 {
            0
        } else {
            line(&self.c, self.c.before().start)
        };
        const STARTS: [&str; 13] = [
            "return", "if", "switch", "while", "for", "foreach", "do", "continue", "break", "goto",
            "stop", "case", "assert",
        ];
        while !self.c.at_end() && !self.c.is_sign("}") {
            let now = line(&self.c, self.c.place());
            let ended = self.c.before().kind == Tok::Sign && self.c.before().text == ";";
            if ended || now > last {
                return true;
            }
            if self.c.now().kind == Tok::Word && STARTS.contains(&&*self.c.now().text) {
                return true;
            }
            last = now;
            self.c.at += 1;
        }
        false
    }

    fn local(&mut self) -> Read<Stmt> {
        let start = self.c.place();
        self.c.at += 1;
        let Some(name) = self.c.type_name()? else {
            return self.c.fail(start, "the variable's type is missing");
        };
        let of = self
            .lib
            .resolve(&name, self.owner)
            .or_else(|error| self.c.fail(start, &error))?;
        let word = self.c.need_word("the variable's name")?;
        let mut count = 1;
        if self.c.take_sign("[") {
            let number = self
                .c
                .take(Tok::Int)
                .and_then(|token| token.text.parse().ok());
            let Some(number) = number else {
                return self.c.fail(self.c.place(), "a number is missing");
            };
            count = number;
            self.c.need_sign("]")?;
        }
        let Outer::Func(func) = self.owner else {
            return self.c.fail(start, "a state has no variable of its own");
        };
        let known = self.lib.func(func);
        let mut own = known
            .parameters
            .iter()
            .chain(&known.locals)
            .chain(&known.result);
        if own.any(|&var| self.lib.var(var).name.eq_ignore_ascii_case(&word.text)) {
            return self.c.fail(
                word.start,
                &format!("{} is already a variable here", word.text),
            );
        }
        let of = if count > 1 {
            Type::Fixed(Rc::new(of), count)
        } else {
            of
        };
        let var = self.lib.add_var(Var {
            name: word.text,
            of,
            flags: 0,
            inner_flags: 0,
            category: "None".into(),
            outer: self.owner,
        });
        self.lib.funcs[func.0 as usize].locals.push(var);
        Ok(Some(Stmt {
            node: Action::Local,
            start,
            end: self.c.before().end,
        }))
    }

    fn condition(&mut self) -> Result<Expr> {
        self.c.need_sign("(")?;
        let condition = self.boolean()?;
        self.c.need_sign(")")?;
        Ok(condition)
    }

    fn boolean(&mut self) -> Result<Expr> {
        let Some(condition) = self.expression()? else {
            return self.c.fail(self.c.place(), "a condition is missing");
        };
        if self.of(&condition) != Some(Type::Bool) {
            return self.c.fail(condition.start, "a condition is true or false");
        }
        Ok(condition)
    }

    fn line(&mut self) -> Read<Stmt> {
        let token = self.c.now().clone();
        let mut end = token.end;
        let word = token.text.to_ascii_lowercase();
        let taken = |body: &mut Self| body.c.at += 1;
        let colon = self.c.peek(1).kind == Tok::Sign && self.c.peek(1).text == ":";
        let node = match &*word {
            _ if token.kind == Tok::End => return Ok(None),
            "local" => {
                return self
                    .c
                    .fail(token.start, "variables come first in a function");
            }
            "return" => {
                taken(self);
                Action::Return(self.result(&token)?)
            }
            "if" => {
                taken(self);
                let condition = self.condition()?;
                let then = self.block_or_line()?;
                end = then.end;
                let mut other = None;
                if self.c.take_word("else") {
                    let block = self.block_or_line()?;
                    end = block.end;
                    other = Some(block);
                }
                Action::If(condition, then, other)
            }
            "switch" => {
                taken(self);
                self.c.need_sign("(")?;
                let Some(value) = self.expression()? else {
                    return self
                        .c
                        .fail(self.c.place(), "the value to switch on is missing");
                };
                self.c.need_sign(")")?;
                self.switches.push(self.of(&value));
                let mut block = self.block_or_line()?;
                self.switches.pop();
                let first = block.lines.first().map(|line| &line.node);
                if !matches!(first, Some(Action::Case(_) | Action::Default)) {
                    return self.c.fail(token.start, "a switch starts with a case");
                }
                let is_default = |line: &Stmt| matches!(line.node, Action::Default);
                let default = block.lines.iter().position(is_default);
                match default {
                    None => {
                        let end = block.end;
                        block.lines.push(Stmt {
                            node: Action::Default,
                            start: end,
                            end,
                        });
                    }
                    Some(at) => {
                        let after = &block.lines[at + 1..];
                        let wrong =
                            |line: &Stmt| matches!(line.node, Action::Case(_) | Action::Default);
                        if let Some(line) = after.iter().find(|line| wrong(line)) {
                            return self.c.fail(line.start, "the default case comes last");
                        }
                    }
                }
                Action::Switch(value, block)
            }
            "while" => {
                taken(self);
                let condition = self.condition()?;
                self.loops += 1;
                let block = self.block_or_line()?;
                self.loops -= 1;
                Action::While(condition, block)
            }
            "for" => {
                taken(self);
                self.c.need_sign("(")?;
                let first = self.line()?;
                if first
                    .as_ref()
                    .is_some_and(|line| !matches!(line.node, Action::Set(..)))
                {
                    return self
                        .c
                        .fail(token.start, "a for starts by setting a variable");
                }
                self.c.need_sign(";")?;
                let condition = self.boolean()?;
                self.c.need_sign(";")?;
                let step = self.line()?;
                self.c.need_sign(")")?;
                self.loops += 1;
                let block = self.block_or_line()?;
                self.loops -= 1;
                Action::For(first.map(Box::new), condition, step.map(Box::new), block)
            }
            "foreach" => {
                taken(self);
                let walk = self.walk(&token)?;
                self.loops += 1;
                self.each += 1;
                self.opened += 1;
                self.nests.push(self.opened);
                let block = self.block_or_line()?;
                self.nests.pop();
                self.each -= 1;
                self.loops -= 1;
                Action::ForEach(walk, block)
            }
            "do" => {
                taken(self);
                self.loops += 1;
                let block = self.block_or_line()?;
                self.loops -= 1;
                let until = self.c.now().clone();
                if !self.c.take_word("until") {
                    return self.c.fail(self.c.place(), "until is missing");
                }
                let condition = self.condition()?;
                let node = Action::DoUntil(condition, block);
                return Ok(Some(Stmt {
                    node,
                    start: until.start,
                    end: until.end,
                }));
            }
            "continue" | "break" => {
                taken(self);
                let is_break = word == "break";
                if self.loops == 0 && !(is_break && !self.switches.is_empty()) {
                    return self.c.fail(token.start, &format!("nothing here to {word}"));
                }
                if is_break {
                    Action::Break
                } else {
                    Action::Continue
                }
            }
            "goto" => {
                taken(self);
                if matches!(self.owner, Outer::State(_)) && self.each == 0 {
                    let Some(label) = self.expression()? else {
                        return self.c.fail(token.start, "the label is missing");
                    };
                    end = label.end;
                    if let Node::Name(name) = &label.node {
                        self.gotos.push((name.clone(), self.nest(), token.start));
                    }
                    Action::StateGoto(label)
                } else {
                    let label = self.c.need_word("the label")?;
                    end = label.end;
                    self.gotos
                        .push((label.text.clone(), self.nest(), token.start));
                    Action::Goto(self.gotos.len() - 1)
                }
            }
            "stop" => {
                taken(self);
                if !matches!(self.owner, Outer::State(_)) {
                    return self.c.fail(token.start, "only a state stops");
                }
                Action::Stop
            }
            "case" => {
                taken(self);
                let Some(of) = self.switches.last().cloned() else {
                    return self.c.fail(token.start, "a case lies in a switch");
                };
                let Some(value) = self.expression()? else {
                    return self.c.fail(self.c.place(), "the case's value is missing");
                };
                let value = self.case(of, value)?;
                self.c.need_sign(":")?;
                Action::Case(value)
            }
            "default" if colon => {
                taken(self);
                if self.switches.is_empty() {
                    return self.c.fail(token.start, "a case lies in a switch");
                }
                self.c.need_sign(":")?;
                Action::Default
            }
            "assert" => {
                taken(self);
                let condition = self.condition()?;
                end = self.c.before().end;
                Action::Assert(condition)
            }
            _ if token.kind == Tok::Word && colon => {
                self.c.at += 2;
                end = self.c.before().end;
                if self
                    .labels
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(&token.text))
                {
                    return self
                        .c
                        .fail(token.start, &format!("there are two labels {}", token.text));
                }
                self.labels.push((token.text.clone(), self.nest()));
                Action::Label(self.labels.len() - 1)
            }
            _ => return self.set_or_run(),
        };
        Ok(Some(Stmt {
            node,
            start: token.start,
            end,
        }))
    }

    fn nest(&self) -> u32 {
        self.nests.last().copied().unwrap_or(0)
    }

    fn result(&mut self, token: &Token) -> Read<Expr> {
        let Outer::Func(func) = self.owner else {
            return self.c.fail(token.start, "only a function returns");
        };
        let of = self.lib.result(func).cloned();
        if self.c.is_sign(";") {
            return match of {
                Some(_) => self.c.fail(token.start, "the function gives a value"),
                None => Ok(None),
            };
        }
        let Some(value) = self.expression()? else {
            return self
                .c
                .fail(self.c.place(), "the value to return is missing");
        };
        let Some(of) = of else {
            return self.c.fail(token.start, "the function gives no value");
        };
        let given = self.of(&value);
        if !self.lib.accepts(&of, given.as_ref(), false) {
            let [given, of] = [self.show(given.as_ref()), self.show(Some(&of))];
            return self.c.fail(
                token.start,
                &format!("the function gives a {of}, not a {given}"),
            );
        }
        Ok(Some(self.lib.convert(&of, value)))
    }

    fn case(&mut self, of: Option<Type>, mut value: Expr) -> Result<Expr> {
        let Some(of) = of else {
            return self.c.fail(value.start, "the switch has no value");
        };
        if let (Type::Int, Node::Int(_, number)) = (&of, &mut value.node) {
            *number = Number::Int;
        }
        let given = self.of(&value);
        let fits = match (&of, &value.node) {
            (Type::Byte, Node::Int(value, _)) => (0..256).contains(value),
            (Type::Enum(_), Node::Int(..)) => true,
            _ => self.lib.type_equal(Some(&of), given.as_ref()),
        };
        if !fits {
            let what = format!(
                "the case is a {}, not a {}",
                self.show(given.as_ref()),
                self.show(Some(&of))
            );
            return self.c.fail(value.start, &what);
        }
        Ok(self.lib.convert(&of, value))
    }

    fn set_or_run(&mut self) -> Read<Stmt> {
        let Some(expr) = self.expression()? else {
            return Ok(None);
        };
        let (start, end) = (expr.start, expr.end);
        if self.c.take_sign("=") {
            if !expr.is_place() && !expr.is_length() {
                return self.c.fail(start, "only a variable can be set");
            }
            let Some(value) = self.expression()? else {
                return self.c.fail(self.c.place(), "the value to set is missing");
            };
            let given = self.of(&value);
            let Some(of) = self.of(&expr) else {
                return self.c.fail(start, "nothing can be set here");
            };
            if !self.lib.accepts(&of, given.as_ref(), false) {
                let [given, of] = [self.show(given.as_ref()), self.show(Some(&of))];
                return self
                    .c
                    .fail(start, &format!("a {given} cannot be set in a {of}"));
            }
            if matches!(expr.node, Node::Me(_)) {
                return self.c.fail(start, "self cannot be set");
            }
            let value = self.lib.convert(&of, value);
            let end = value.end;
            return Ok(Some(Stmt {
                node: Action::Set(expr, value),
                start,
                end,
            }));
        }
        if !self.acts(&expr) {
            return self.c.fail(start, "this does nothing");
        }
        Ok(Some(Stmt {
            node: Action::Run(expr),
            start,
            end,
        }))
    }

    /// Whether running it changes something.
    fn acts(&self, expr: &Expr) -> bool {
        let out = |op: OpId| {
            let func = self.lib.func(self.lib.operator(op).func);
            func.parameters
                .iter()
                .any(|&var| self.lib.var(var).flags & OUT != 0)
        };
        match &expr.node {
            Node::Call(_) | Node::Postfix(..) => true,
            Node::Member(member) => matches!(member.inner.node, Node::Call(_)),
            Node::Prefix(op, _) | Node::Infix(op, _) => out(*op),
            Node::List(list) => list.op != ListOp::Length,
            Node::Walk(_) => true,
            Node::Choice(parts, _) => self.acts(&parts[1]) && self.acts(&parts[2]),
            _ => false,
        }
    }

    fn walk(&mut self, token: &Token) -> Result<Expr> {
        self.in_iterator = true;
        let walk = self.composite();
        self.in_iterator = false;
        let Some(walk) = walk? else {
            return self.c.fail(self.c.place(), "what to go through is missing");
        };
        let call = match &walk.node {
            Node::Call(call) => Some(call),
            Node::Member(member) => match &member.inner.node {
                Node::Call(call) => Some(call),
                _ => None,
            },
            _ => None,
        };
        if let Some(call) = call {
            let func = self.lib.called(call).filter(|_| !call.delegate);
            if func.is_none_or(|func| self.lib.func(func).flags & ITERATOR == 0) {
                return self.c.fail(
                    token.start,
                    "foreach goes through a list, or with an iterator",
                );
            }
            let types: Vec<Option<Type>> = call
                .arguments
                .iter()
                .take(2)
                .map(|argument| argument.as_ref().and_then(|argument| self.of(argument)))
                .collect();
            if let [Some(Type::ClassOf(class)), Some(Type::Class(var))] = &types[..]
                && !self.lib.is_a(*var, *class)
            {
                return self.c.fail(token.start, "the variable is of another class");
            }
            return Ok(walk);
        }
        let inner = match &walk.node {
            Node::Member(member) => &member.inner.node,
            other => other,
        };
        if matches!(inner, Node::Walk(_)) {
            Ok(walk)
        } else {
            self.c.fail(
                token.start,
                "foreach goes through a list, or with an iterator",
            )
        }
    }

    fn expression(&mut self) -> Read<Expr> {
        let Some(condition) = self.binary(u32::MAX)? else {
            return Ok(None);
        };
        if !self.c.take_sign("?") {
            return Ok(Some(condition));
        }
        let of = self.of(&condition);
        if !self.lib.accepts(&Type::Bool, of.as_ref(), false) {
            return self.c.fail(condition.start, "a condition is true or false");
        }
        let Some(mut yes) = self.expression()? else {
            return self.c.fail(self.c.place(), "a value is missing after ?");
        };
        self.c.need_sign(":")?;
        let Some(mut no) = self.expression()? else {
            return self.c.fail(self.c.place(), "a value is missing after :");
        };
        let [mut a, mut b] = [self.of(&yes), self.of(&no)];
        let as_other = |of: &Option<Type>| match of {
            Some(Type::Int) => Some(Number::Int),
            Some(Type::Byte | Type::Enum(_)) => Some(Number::Byte),
            _ => None,
        };
        if let Node::Int(_, number) = &mut no.node {
            *number = as_other(&a).unwrap_or(*number);
            b = self.of(&no);
        } else if let Node::Int(_, number) = &mut yes.node {
            *number = as_other(&b).unwrap_or(*number);
            a = self.of(&yes);
        }
        let of = if self.lib.type_equal(a.as_ref(), b.as_ref()) {
            None
        } else {
            let common = |a: ClassId, b: ClassId| {
                self.lib
                    .parents(a)
                    .find(|&id| self.lib.parents(b).any(|other| other == id))
            };
            let of = match (&a, &b) {
                (Some(Type::Class(a)), Some(Type::Class(b))) => common(*a, *b).map(Type::Class),
                (Some(Type::ClassOf(a)), Some(Type::ClassOf(b))) => {
                    common(*a, *b).map(Type::ClassOf)
                }
                _ => None,
            };
            if of.is_none() {
                return self.c.fail(yes.start, "both values must be of one type");
            }
            of
        };
        let (start, end) = (condition.start, no.end);
        Ok(Some(Expr::new(
            Node::Choice(Box::new([condition, yes, no]), of),
            start,
            end,
        )))
    }

    /// The operator that comes next between two values, as it is written,
    /// and how many tokens it takes.
    fn sign(&self) -> Option<(String, usize)> {
        let now = self.c.now();
        let next = self.c.peek(1);
        if self.c.is_sign(">")
            && next.text == ">"
            && next.kind == Tok::Sign
            && next.start == now.start + 1
        {
            return Some((">>".into(), 2));
        }
        let is = match now.kind {
            Tok::Sign => true,
            Tok::Word => self.lib.is_word_operator(&now.text),
            _ => false,
        };
        is.then(|| (now.text.clone(), 1))
    }

    fn binary(&mut self, limit: u32) -> Read<Expr> {
        let Some(mut left) = self.unary()? else {
            return Ok(None);
        };
        self.check_number(&left)?;
        while let Some((sign, tokens)) = self.sign() {
            let known = self.lib.operators(BETWEEN, &sign).to_vec();
            let precedence = known
                .last()
                .map(|&op| u32::from(self.lib.func(self.lib.operator(op).func).precedence));
            let Some(precedence) = precedence.filter(|&precedence| precedence < limit) else {
                break;
            };
            if left.is_length() && matches!(&*sign, "+=" | "-=" | "*=" | "/=") {
                return self.c.fail(left.start, "a list's length can only be set");
            }
            let at = self.c.place();
            self.c.at += tokens;
            let Some(right) = self.binary(precedence)? else {
                return self
                    .c
                    .fail(self.c.place(), &format!("a value is missing after {sign}"));
            };
            left = self.join(&sign, at, &known, left, right)?;
        }
        Ok(Some(left))
    }

    fn join(
        &mut self,
        sign: &str,
        at: usize,
        known: &[OpId],
        left: Expr,
        right: Expr,
    ) -> Result<Expr> {
        let [a, b] = [self.of(&left), self.of(&right)];
        let (start, end) = (left.start, right.end);
        let operands = |op: OpId| {
            let func = self.lib.func(self.lib.operator(op).func);
            (func.parameters[0], func.parameters[1])
        };
        let costs = known.iter().map(|&op| {
            let (x, y) = operands(op);
            (
                op,
                self.lib
                    .cost(x, a.as_ref())
                    .max(self.lib.cost(y, b.as_ref())),
            )
        });
        let costs: Vec<(OpId, u32)> = costs.collect();
        let best = costs
            .iter()
            .map(|&(_, cost)| cost)
            .min()
            .unwrap_or(u32::MAX);
        if best < u32::MAX {
            let mut fits = costs.iter().filter(|&&(_, cost)| cost == best);
            let (Some(&(op, _)), None) = (fits.next(), fits.next()) else {
                return self.c.fail(
                    at,
                    &format!("{sign} fits these values in more than one way"),
                );
            };
            let (x, y) = operands(op);
            let [mut x, mut y] = [x, y].map(|var| self.lib.var(var).of.clone());
            if matches!(x, Type::Class(class) if self.lib.class(class).interface) {
                x = a.or(b).unwrap_or(x);
                y = x.clone();
            }
            let parts = Box::new([self.lib.convert(&x, left), self.lib.convert(&y, right)]);
            return Ok(Expr::new(Node::Infix(op, parts), start, end));
        }
        let equal = sign == "==";
        if equal || sign == "!=" {
            let delegate = |of: &Option<Type>| matches!(of, Some(Type::Delegate(..)));
            let none = |of: &Option<Type>| of.is_none();
            if delegate(&a) && (delegate(&b) || none(&b) || b == Some(Type::Bool))
                || delegate(&b) && none(&a)
            {
                let mut parts = [left, right];
                for part in &mut parts {
                    if let Node::None { delegate } = &mut part.node {
                        *delegate = true;
                    }
                }
                return Ok(Expr::new(
                    Node::SameDelegate(equal, Box::new(parts)),
                    start,
                    end,
                ));
            }
            if let (Some(Type::Struct(x)), Some(Type::Struct(y))) = (&a, &b)
                && x == y
            {
                let node = Node::SameStruct(*x, equal, Box::new([left, right]));
                return Ok(Expr::new(node, start, end));
            }
        }
        let [a, b] = [self.show(a.as_ref()), self.show(b.as_ref())];
        self.c.fail(at, &format!("{sign} takes no {a} with a {b}"))
    }

    fn check_number(&self, expr: &Expr) -> Result {
        match expr.node {
            Node::Int(value, _) if i32::try_from(value).is_err() => {
                self.c.fail(expr.start, &format!("{value} is too large"))
            }
            _ => Ok(()),
        }
    }

    /// The operator on one value of this very type.
    fn single(&self, place: usize, sign: &str, of: &Type, at: usize) -> Result<OpId> {
        let found = self.lib.operators(place, sign).iter().copied().find(|&op| {
            let func = self.lib.func(self.lib.operator(op).func);
            let var = &self.lib.var(func.parameters[0]).of;
            let kinds = (self.lib.kind(var), self.lib.kind(of));
            var.is(of) || matches!(kinds, (Kind::Vector, Kind::Vector))
        });
        match found {
            Some(op) => Ok(op),
            None => self
                .c
                .fail(at, &format!("{sign} takes no {}", self.show(Some(of)))),
        }
    }

    fn unary(&mut self) -> Read<Expr> {
        let token = self.c.now().clone();
        let sign = if token.kind == Tok::Sign {
            &*token.text
        } else {
            ""
        };
        match sign {
            "++" | "--" => {
                self.c.at += 1;
                let Some(value) = self.composite()? else {
                    return Ok(None);
                };
                let of = self.of(&value);
                let of = of.filter(|of| matches!(of, Type::Int | Type::Byte));
                let Some(of) = of.filter(|_| value.is_place()) else {
                    return self
                        .c
                        .fail(value.start, &format!("{sign} takes a variable that counts"));
                };
                let op = self.single(BEFORE, sign, &of, token.start)?;
                let end = value.end;
                return Ok(Some(Expr::new(
                    Node::Prefix(op, Box::new(value)),
                    token.start,
                    end,
                )));
            }
            "!" | "-" | "~" => {
                self.c.at += 1;
                let Some(mut value) = self.unary()? else {
                    return Ok(None);
                };
                match (&mut value.node, sign) {
                    (Node::Int(number, kind), "-") => {
                        *number = -*number;
                        *kind = Number::Int;
                        return Ok(Some(value));
                    }
                    (Node::Float(number), "-") => {
                        *number = -*number;
                        return Ok(Some(value));
                    }
                    (Node::Int(_, kind), "~") => {
                        *kind = Number::Int;
                        self.check_number(&value)?;
                    }
                    _ => {}
                }
                let of = match self.of(&value) {
                    Some(Type::Byte) if sign == "-" => Type::Int,
                    Some(of) => of,
                    None => return self.c.fail(value.start, &format!("{sign} takes a value")),
                };
                let op = self.single(BEFORE, sign, &of, token.start)?;
                let end = value.end;
                return Ok(Some(Expr::new(
                    Node::Prefix(op, Box::new(value)),
                    token.start,
                    end,
                )));
            }
            _ => {}
        }
        let Some(value) = self.composite()? else {
            return Ok(None);
        };
        let sign = ["++", "--"].into_iter().find(|sign| self.c.is_sign(sign));
        let Some(sign) = sign else {
            return Ok(Some(value));
        };
        self.c.at += 1;
        let of = self
            .of(&value)
            .filter(|of| matches!(of, Type::Int | Type::Byte));
        let Some(of) = of.filter(|_| value.is_place()) else {
            return self
                .c
                .fail(value.start, &format!("{sign} takes a variable that counts"));
        };
        let op = self.single(AFTER, sign, &of, value.start)?;
        let (start, end) = (value.start, self.c.before().end);
        Ok(Some(Expr::new(
            Node::Postfix(op, Box::new(value)),
            start,
            end,
        )))
    }

    /// A constant's value in its place.
    fn unfold(&self, expr: Expr) -> Expr {
        match expr.declaration() {
            Some(Symbol::Const(id)) => self.lib.constant(id).value.clone(),
            _ => expr,
        }
    }

    fn composite(&mut self) -> Read<Expr> {
        let Some(mut left) = self.access(false)? else {
            return Ok(None);
        };
        if self.is_static {
            let own = |symbol: Symbol| match symbol {
                Symbol::Var(var) => matches!(self.lib.var(var).outer, Outer::Class(_)),
                Symbol::Func(func) => self.lib.func(func).flags & STATIC == 0,
                _ => false,
            };
            let wrong = match &left.node {
                Node::Call(call) => call.function.plain().is_some_and(own),
                _ => left
                    .plain()
                    .is_some_and(|s| matches!(s, Symbol::Var(_)) && own(s)),
            };
            if wrong {
                return self
                    .c
                    .fail(left.start, "a static function has no object to use this of");
            }
        }
        while self.c.take_sign(".") {
            left = self.member_of(left)?;
        }
        Ok(Some(self.unfold(left)))
    }

    /// Reads what comes after a dot.
    fn member_of(&mut self, left: Expr) -> Result<Expr> {
        let of = self.of(&left);
        if let Some(Type::Array(inner)) = &of {
            return self.list(left, inner);
        }
        let at = self.c.place();
        let mut is_const = false;
        let mut is_static = false;
        if self.c.take_word("const") {
            if !matches!(
                (&of, &left.node),
                (Some(Type::ClassOf(_)), Node::Object(..))
            ) {
                return self.c.fail(at, "const follows a class");
            }
            self.c.need_sign(".")?;
            is_const = true;
        } else if self.c.is_word("static")
            && of
                .as_ref()
                .is_some_and(|of| self.lib.kind(of) == Kind::Object)
        {
            self.c.at += 1;
            self.c.need_sign(".")?;
            is_static = true;
        }
        let scope = match &of {
            Some(Type::Class(class)) => (Outer::Class(*class), false),
            Some(Type::Struct(id)) => (Outer::Struct(*id), true),
            Some(Type::ClassOf(class)) => {
                let through = is_const || is_static || self.c.is_word("default");
                let class = if through {
                    Some(*class)
                } else {
                    self.lib.find_class("Class")
                };
                (class.map_or(Outer::None, Outer::Class), false)
            }
            other => {
                let what = format!("a {} holds nothing by name", self.show(other.as_ref()));
                return self.c.fail(left.start, &what);
            }
        };
        self.scopes.push(scope);
        let right = self.access(is_static);
        self.scopes.pop();
        let Some(mut right) = right? else {
            return self
                .c
                .fail(self.c.place(), "a name is missing after the dot");
        };
        if is_const && !matches!(right.declaration(), Some(Symbol::Const(_))) {
            return self.c.fail(right.start, "const is followed by a constant");
        }
        if let Node::Call(call) = &mut right.node {
            call.interface |= !call.delegate
                && of
                    .as_ref()
                    .is_some_and(|of| self.lib.kind(of) == Kind::Interface);
            if scope.1 {
                return self.c.fail(right.start, "a struct holds nothing to call");
            }
        }
        if let Some(Symbol::Value(..)) = right.plain() {
            return Ok(right);
        }
        let through_class = matches!(of, Some(Type::ClassOf(_)));
        let start = left.start;
        let join = |left: Expr, inner: Expr| {
            let default = matches!(inner.node, Node::Symbol { default: true, .. });
            let class = through_class && (is_static || default);
            let end = inner.end;
            let member = Member {
                of: left,
                inner,
                class,
                structure: scope.1,
            };
            Expr::new(Node::Member(Box::new(member)), start, end)
        };
        // An index, or what is done to a list, applies to the whole.
        let end = right.end;
        Ok(match right.node {
            Node::Index(parts) => {
                let [list, index] = *parts;
                Expr::new(Node::Index(Box::new([join(left, list), index])), start, end)
            }
            Node::Walk(parts) => {
                let (list, value, index) = *parts;
                Expr::new(
                    Node::Walk(Box::new((join(left, list), value, index))),
                    start,
                    end,
                )
            }
            Node::List(mut list) if list.op == ListOp::Length => {
                list.list = join(left, list.list);
                Expr::new(Node::List(list), start, end)
            }
            _ => join(left, right),
        })
    }

    fn list(&mut self, list: Expr, inner: &Type) -> Result<Expr> {
        use ListOp::*;
        let start = list.start;
        let word = self.c.now().clone();
        let count = |body: &mut Self| body.argument(&Type::Int);
        let known = [
            ("length", Length),
            ("add", Add),
            ("additem", AddItem),
            ("insert", Insert),
            ("insertitem", InsertItem),
            ("remove", Remove),
            ("removeitem", RemoveItem),
            ("find", Find),
            ("sort", Sort),
        ];
        let found = known.iter().find(|(name, _)| self.c.is_word(name));
        let Some(&(_, mut op)) = found else {
            return self
                .c
                .fail(word.start, &format!("a list has no {}", word.text));
        };
        self.c.at += 1;
        let mut arguments = Vec::new();
        if op != Length {
            self.c.need_sign("(")?;
            match op {
                Add => arguments.push(count(self)?),
                AddItem | RemoveItem => arguments.push(self.argument(inner)?),
                Insert | Remove => {
                    arguments.push(count(self)?);
                    self.c.need_sign(",")?;
                    arguments.push(count(self)?);
                }
                InsertItem => {
                    arguments.push(count(self)?);
                    self.c.need_sign(",")?;
                    arguments.push(self.argument(inner)?);
                }
                Find => {
                    if let Type::Struct(id) = inner {
                        op = FindMember;
                        let name = self.expression()?;
                        let var = match name.as_ref().map(|name| &name.node) {
                            Some(Node::Name(name)) => {
                                let vars = &self.lib.structure(*id).vars;
                                let same = |&&var: &&VarId| {
                                    self.lib.var(var).name.eq_ignore_ascii_case(name)
                                };
                                vars.iter().find(same).copied()
                            }
                            _ => None,
                        };
                        let (Some(name), Some(var)) = (name, var) else {
                            let what = format!("a {} has no such variable", self.show(Some(inner)));
                            return self.c.fail(word.start, &what);
                        };
                        arguments.push(name);
                        self.c.need_sign(",")?;
                        let of = self.lib.var(var).of.clone();
                        arguments.push(self.argument(&of)?);
                    } else {
                        arguments.push(self.argument(inner)?);
                    }
                }
                _ => arguments.push(self.order(inner)?),
            }
            self.c.need_sign(")")?;
        }
        let end = self.c.before().end;
        Ok(Expr::new(
            Node::List(Box::new(List {
                list,
                op,
                arguments,
            })),
            start,
            end,
        ))
    }

    fn argument(&mut self, of: &Type) -> Result<Expr> {
        let Some(value) = self.expression()? else {
            return self.c.fail(self.c.place(), "a value is missing");
        };
        let given = self.of(&value);
        if !self.lib.accepts(of, given.as_ref(), false) && !matches!(of, Type::Delegate(..)) {
            let what = format!(
                "this takes a {}, not a {}",
                self.show(Some(of)),
                self.show(given.as_ref())
            );
            return self.c.fail(value.start, &what);
        }
        Ok(self.lib.convert(of, value))
    }

    /// The function that sorts a list.
    fn order(&mut self, inner: &Type) -> Result<Expr> {
        let Some(value) = self.expression()? else {
            return self.c.fail(self.c.place(), "a function is missing");
        };
        if let Some(Type::Delegate(func, _)) = self.of(&value) {
            let known = self.lib.func(func);
            let fits = |&var: &VarId| self.lib.accepts(&self.lib.var(var).of, Some(inner), false);
            if self.lib.result(func) == Some(&Type::Int)
                && known.parameters.len() == 2
                && known.parameters.iter().all(fits)
            {
                return Ok(value);
            }
        }
        self.c.fail(
            value.start,
            "a list is sorted by a function that compares two of its values",
        )
    }

    fn access(&mut self, is_static: bool) -> Read<Expr> {
        let Some(mut expr) = self.meta_cast()? else {
            return Ok(None);
        };
        if is_static {
            let fits = matches!(expr.plain(), Some(Symbol::Func(func))
                if self.lib.func(func).flags & STATIC != 0);
            if !fits {
                return self
                    .c
                    .fail(expr.start, "static is followed by a static function");
            }
        }
        loop {
            if self.c.take_sign("(") {
                let (called, stop) = self.call(expr)?;
                expr = called;
                if stop {
                    break;
                }
            } else if self.c.take_sign("[") {
                expr = self.index(expr)?;
            } else {
                break;
            }
        }
        Ok(Some(expr))
    }

    /// Reads something as if nothing were before it.
    fn outside<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.scopes.push(self.scopes[0]);
        let found = read(self);
        self.scopes.pop();
        found
    }

    fn index(&mut self, list: Expr) -> Result<Expr> {
        let of = self.of(&list);
        if !matches!(of, Some(Type::Array(_) | Type::Fixed(..))) {
            return self.c.fail(list.start, "only a list has places");
        }
        let Some(mut index) = self.outside(Self::expression)? else {
            return self
                .c
                .fail(self.c.place(), "a place in the list is missing");
        };
        if let Node::Int(value, number) = &mut index.node {
            *number = Number::Int;
            let end = if let Some(Type::Fixed(_, count)) = of {
                i64::from(count)
            } else {
                i64::MAX
            };
            if !(0..end).contains(value) {
                return self.c.fail(index.start, "the list has no such place");
            }
        }
        if !matches!(self.of(&index), Some(Type::Int | Type::Byte)) {
            return self.c.fail(index.start, "a place in a list is a number");
        }
        self.c.need_sign("]")?;
        let (start, end) = (list.start, self.c.before().end);
        Ok(Expr::new(Node::Index(Box::new([list, index])), start, end))
    }

    /// Reads a call past its bracket. Also whether what follows belongs to
    /// something else.
    fn call(&mut self, expr: Expr) -> Result<(Expr, bool)> {
        let (func, delegate) = match expr.plain().or(expr.declaration()) {
            Some(Symbol::Func(func)) => (Some(func), false),
            Some(Symbol::Var(var)) => match self.lib.var(var).of {
                Type::Delegate(func, _) => (Some(func), true),
                _ => (None, false),
            },
            _ => (None, false),
        };
        if let Some(func) = func {
            return Ok((self.call_of(expr, func, delegate)?, false));
        }
        if self.in_iterator {
            return Ok((self.list_walk(expr)?, false));
        }
        let name = match &expr.node {
            Node::Symbol {
                name,
                default: false,
                ..
            } => Some(name.clone()),
            _ => None,
        };
        if let Some(name) = &name
            && let Some(of) = self.lib.find_type(name).filter(|_| self.is_free())
        {
            return Ok((self.cast_to(of, expr.start)?, false));
        }
        if self.in_new {
            self.c.at -= 1;
            return Ok((expr, true));
        }
        if let Some(name) = &name {
            let scope = self.scopes.last().map_or(Outer::None, |scope| scope.0);
            if let Some(symbol) = self.lib.member(scope, name, true) {
                return self.call(Expr::symbol(symbol, name, expr.start, expr.end));
            }
        }
        self.c.fail(expr.start, "only a function can be called")
    }

    fn call_of(&mut self, function: Expr, func: FuncId, delegate: bool) -> Result<Expr> {
        let known = self.lib.func(func).clone();
        if known.flags & LATENT != 0 && (!matches!(self.owner, Outer::State(_)) || self.each > 0) {
            return self.c.fail(
                function.start,
                "only a state's code can wait for this function",
            );
        }
        let start = function.start;
        let count = known.parameters.len();
        let arguments = self.outside(|body| {
            let mut arguments: Vec<Option<Expr>> = Vec::new();
            for (i, &id) in known.parameters.iter().enumerate() {
                let parameter = body.lib.var(id).clone();
                let optional = parameter.flags & OPTIONAL != 0;
                let left_out = if i + 1 == count {
                    body.c.is_sign(")")
                } else {
                    body.c.take_sign(",")
                };
                if left_out {
                    if !optional {
                        let what = format!("{} is missing", parameter.name);
                        return body.c.fail(body.c.place(), &what);
                    }
                    arguments.push(None);
                    continue;
                }
                let at = body.c.place();
                let Some(value) = body.expression()? else {
                    let rest = &known.parameters[i..];
                    if rest
                        .iter()
                        .all(|&id| body.lib.var(id).flags & OPTIONAL != 0)
                    {
                        arguments.resize(count, None);
                        break;
                    }
                    return body.c.fail(at, &format!("{} is missing", parameter.name));
                };
                let value = body.pass(&known, &parameter, &arguments, value)?;
                arguments.push(Some(value));
                if !body.c.take_sign(",") {
                    break;
                }
            }
            Ok(arguments)
        });
        let mut arguments = arguments?;
        let needed = known.parameters.iter();
        let needed = needed
            .filter(|&&id| self.lib.var(id).flags & OPTIONAL == 0)
            .count();
        if arguments.len() < needed {
            let what = format!("{} takes {needed} values at least", known.name);
            return self.c.fail(start, &what);
        }
        arguments.resize(count, None);
        self.c.need_sign(")")?;
        let end = self.c.before().end;
        let call = Call {
            function,
            arguments,
            delegate,
            interface: false,
        };
        Ok(Expr::new(Node::Call(Box::new(call)), start, end))
    }

    /// Checks and casts what a function is given.
    fn pass(
        &mut self,
        func: &super::library::Func,
        parameter: &Var,
        before: &[Option<Expr>],
        value: Expr,
    ) -> Result<Expr> {
        let given = self.of(&value);
        if !self
            .lib
            .accepts(&parameter.of, given.as_ref(), parameter.flags & COERCE != 0)
        {
            let [asked, given] = [self.show(Some(&parameter.of)), self.show(given.as_ref())];
            let what = format!(
                "{} takes a {asked} for {}, not a {given}",
                func.name, parameter.name
            );
            return self.c.fail(value.start, &what);
        }
        let value = self.lib.convert(&parameter.of, value);
        if parameter.flags & (OUT | CONST) != OUT {
            return Ok(value);
        }
        let place = |expr: &Expr| {
            let fixed = match expr.declaration() {
                Some(Symbol::Var(var)) => self.lib.var(var).flags & CONST != 0,
                _ => false,
            };
            expr.is_place() && !fixed && !matches!(expr.node, Node::Me(_))
        };
        let fits = match &value.node {
            Node::Choice(parts, _) => place(&parts[1]) && place(&parts[2]),
            _ => place(&value),
        };
        if !fits {
            let what = format!(
                "{} changes {}: only a variable can stand here",
                func.name, parameter.name
            );
            return self.c.fail(value.start, &what);
        }
        let mut asked = parameter.of.clone();
        if func.flags & ITERATOR != 0 {
            let first = before.first().and_then(|first| self.of(first.as_ref()?));
            let base = func
                .parameters
                .first()
                .map(|&id| self.lib.var(id).of.clone());
            if let (Some(Type::ClassOf(class)), Type::Class(own), Some(Type::ClassOf(base))) =
                (first, &asked, base)
                && self.lib.is_a(*own, base)
            {
                asked = Type::Class(class);
            }
        }
        let list_of_base = match (&asked, &given) {
            (Type::Array(a), Some(Type::Array(b))) => match (&**a, &**b) {
                (Type::Class(a), Type::Class(b)) => self.lib.is_a(*a, *b),
                _ => false,
            },
            _ => false,
        };
        let number = matches!((&asked, &value.node), (Type::Enum(_), Node::Int(..)));
        if !number && !list_of_base && !self.lib.type_equal(Some(&asked), given.as_ref()) {
            let [asked, given] = [self.show(Some(&asked)), self.show(given.as_ref())];
            let what = format!(
                "{} changes {}: it takes a {asked}, not a {given}",
                func.name, parameter.name
            );
            return self.c.fail(value.start, &what);
        }
        Ok(value)
    }

    fn list_walk(&mut self, list: Expr) -> Result<Expr> {
        let Some(Type::Array(inner)) = self.of(&list) else {
            return self.c.fail(
                list.start,
                "foreach goes through a list, or with an iterator",
            );
        };
        let third = self.lib.third;
        let start = list.start;
        let (value, index) = self.outside(|body| {
            let Some(value) = body.composite()? else {
                return body.c.fail(body.c.place(), "the variable is missing");
            };
            let given = body.of(&value);
            let base = match (&given, &*inner) {
                (Some(Type::Class(a)), Type::Class(b)) => !third && body.lib.is_a(*b, *a),
                _ => false,
            };
            if !value.is_place() || !base && !body.lib.type_equal(given.as_ref(), Some(&inner)) {
                let what = format!("the variable must be a {}", body.show(Some(&inner)));
                return body.c.fail(value.start, &what);
            }
            let mut index = None;
            if !body.c.take_sign(")") {
                body.c.need_sign(",")?;
                if !body.c.take_sign(")") {
                    let place = body.composite()?;
                    let place =
                        place.filter(|place| place.is_place() && body.of(place) == Some(Type::Int));
                    let Some(place) = place else {
                        return body.c.fail(value.start, "the place is kept in an int");
                    };
                    index = Some(place);
                    body.c.need_sign(")")?;
                }
            }
            Ok((value, index))
        })?;
        let end = self.c.before().end;
        Ok(Expr::new(
            Node::Walk(Box::new((list, value, index))),
            start,
            end,
        ))
    }

    fn meta_cast(&mut self) -> Read<Expr> {
        let next = self.c.peek(1);
        if !(self.c.is_word("class") && next.kind == Tok::Sign && next.text == "<") {
            return self.primary();
        }
        let start = self.c.place();
        self.c.at += 2;
        let name = self.c.need_word("the class")?;
        self.c.need_sign(">")?;
        let Some(class) = self.lib.find_class(&name.text) else {
            return self
                .c
                .fail(name.start, &format!("no class {} exists", name.text));
        };
        self.c.need_sign("(")?;
        let Some(value) = self.expression()? else {
            return self.c.fail(self.c.place(), "a value is missing");
        };
        self.c.need_sign(")")?;
        let fits = match self.of(&value) {
            Some(Type::ClassOf(from)) => from != class && self.lib.is_a(class, from),
            Some(Type::Class(from)) => self.lib.class(from).name.eq_ignore_ascii_case("Object"),
            _ => false,
        };
        if !fits {
            return self
                .c
                .fail(value.start, &format!("this is no class<{}>", name.text));
        }
        let end = self.c.before().end;
        Ok(Some(Expr::new(
            Node::Cast(Type::ClassOf(class), Box::new(value)),
            start,
            end,
        )))
    }

    /// Whether nothing comes before the name to read.
    fn is_free(&self) -> bool {
        self.scopes.len() == 1 || self.scopes.last() == self.scopes.first()
    }

    fn primary(&mut self) -> Read<Expr> {
        if let Some(value) = self.c.literal()? {
            return Ok(Some(value));
        }
        let mut token = self.c.now().clone();
        if self.is_free() {
            if self.c.take_word("self") {
                if self.is_static {
                    return self.c.fail(token.start, "a static function has no self");
                }
                return Ok(Some(Expr::new(Node::Me(self.me), token.start, token.end)));
            }
            if self.c.take_word("new") {
                return self.new_object(token.start).map(Some);
            }
            if self.c.take_word("super") {
                return self.super_of(token.start).map(Some);
            }
            if self.c.take_word("global") {
                self.c.need_sign(".")?;
                let name = self.c.need_word("the function's name")?;
                let in_state = matches!(self.owner, Outer::Func(func)
                    if matches!(self.lib.func(func).outer, Outer::State(_)));
                let scope = if in_state {
                    Outer::Class(self.me)
                } else {
                    self.scopes[self.scopes.len() - 1].0
                };
                let Some(symbol @ Symbol::Func(_)) = self.lib.member(scope, &name.text, false)
                else {
                    return self
                        .c
                        .fail(name.start, &format!("no function {} exists", name.text));
                };
                let mut found = Expr::symbol(symbol, &name.text, name.start, name.end);
                if let Node::Symbol { global, .. } = &mut found.node {
                    *global = true;
                }
                return Ok(Some(found));
            }
        }
        let is_default = self.c.take_word("default");
        if is_default {
            self.c.need_sign(".")?;
            token = self.c.now().clone();
        }
        if let Some(word) = self.c.take(Tok::Word) {
            if let Some(name) = self.c.take(Tok::Name) {
                return self.object(&word, &name, true).map(Some);
            }
            return self.name(&token, is_default).map(Some);
        }
        if is_default {
            return self
                .c
                .fail(self.c.place(), "a name is missing after default");
        }
        if self.is_free() && self.c.take_sign("(") {
            let Some(value) = self.expression()? else {
                return self.c.fail(self.c.place(), "a value is missing after (");
            };
            self.c.need_sign(")")?;
            return Ok(Some(value));
        }
        Ok(None)
    }

    /// `Class'Path'`.
    fn object(&mut self, class: &Token, path: &Token, no_actor: bool) -> Result<Expr> {
        let is_class = class.text.eq_ignore_ascii_case("class");
        let name = if is_class { path } else { class };
        let Some(id) = self.lib.find_class(&name.text) else {
            return self
                .c
                .fail(name.start, &format!("no class {} exists", name.text));
        };
        if !is_class && no_actor && self.lib.is_named(id, "Actor") {
            return self.c.fail(class.start, "an actor cannot be written out");
        }
        let of = if is_class {
            Type::ClassOf(id)
        } else {
            Type::Class(id)
        };
        Ok(Expr::new(
            Node::Object(path.text.clone(), of),
            class.start,
            path.end,
        ))
    }

    fn super_of(&mut self, start: usize) -> Result<Expr> {
        let mut state = match self.owner {
            Outer::State(state) => Some(state),
            Outer::Func(func) => match self.lib.func(func).outer {
                Outer::State(state) => Some(state),
                _ => None,
            },
            _ => None,
        };
        let parent = state.and_then(|state| self.lib.state(state).parent);
        let class;
        if self.c.take_sign("(") {
            let name = self.c.need_word("the class")?;
            let known = self.lib.find_class(&name.text);
            let Some(known) = known.filter(|&known| self.lib.is_a(self.me, known)) else {
                return self.c.fail(
                    name.start,
                    &format!("the class does not extend {}", name.text),
                );
            };
            self.c.need_sign(")")?;
            class = known;
            state = parent.or(state);
        } else if state.is_some() {
            class = self.me;
            state = parent;
        } else {
            match self.lib.class(self.me).parent {
                Some(parent) => class = parent,
                None => return self.c.fail(start, "the class extends nothing"),
            }
        }
        self.c.need_sign(".")?;
        let name = self.c.need_word("the function's name")?;
        while let Some(id) = state {
            let known = self.lib.state(id);
            let outer = known.outer;
            if (outer == class || !self.lib.is_a(outer, class))
                && let Some(symbol) = self.lib.member(Outer::State(id), &name.text, true)
            {
                return Ok(up(symbol, &name));
            }
            state = known.parent;
        }
        match self.lib.member(Outer::Class(class), &name.text, true) {
            Some(symbol) => Ok(up(symbol, &name)),
            None => self.c.fail(
                name.start,
                &format!("no class above has a function {}", name.text),
            ),
        }
    }

    fn new_object(&mut self, start: usize) -> Result<Expr> {
        let mut parts = Vec::new();
        if self.c.take_sign("(") {
            let asked = [None, Some(Type::Str), Some(Type::Int)];
            for (i, asked) in asked.iter().enumerate() {
                if i > 0 && !self.c.take_sign(",") {
                    break;
                }
                let Some(value) = self.expression()? else {
                    return self.c.fail(self.c.place(), "a value is missing");
                };
                let given = self.of(&value);
                let fits = asked.as_ref();
                if fits.is_some_and(|asked| !self.lib.accepts(asked, given.as_ref(), false)) {
                    return self.c.fail(value.start, "new takes no such value here");
                }
                parts.push(value);
            }
            self.c.need_sign(")")?;
        }
        self.in_new = true;
        let class = self.expression();
        self.in_new = false;
        let Some(class) = class? else {
            return self.c.fail(self.c.place(), "the class to make is missing");
        };
        let Some(Type::ClassOf(id)) = self.of(&class) else {
            return self.c.fail(class.start, "new takes a class");
        };
        if self.lib.is_named(id, "Actor") {
            return self.c.fail(class.start, "an actor is made with Spawn");
        }
        let mut parts = parts.into_iter();
        let outer = parts.next();
        let within = self
            .lib
            .parents(id)
            .find_map(|id| self.lib.class(id).within);
        if let Some(of) = outer.as_ref().and_then(|outer| self.of(outer)) {
            let within = within.or_else(|| self.lib.find_class("Object"));
            let fits = matches!((of, within), (Type::Class(outer), Some(within))
                if self.lib.is_a(outer, within));
            if !fits {
                return self
                    .c
                    .fail(class.start, "the class cannot be made in that object");
            }
        }
        let mut template = None;
        if self.c.take_sign("(") {
            let Some(value) = self.expression()? else {
                return self.c.fail(self.c.place(), "the template is missing");
            };
            let fits = matches!(self.of(&value), Some(Type::Class(of)) if self.lib.is_a(id, of));
            if !fits {
                return self.c.fail(value.start, "the template is of another class");
            }
            self.c.need_sign(")")?;
            template = Some(value);
        }
        let new = New {
            outer,
            name: parts.next(),
            flags: parts.next(),
            class,
            template,
        };
        Ok(Expr::new(
            Node::New(Box::new(new)),
            start,
            self.c.before().end,
        ))
    }

    /// Finds what a name stands for, or reads the cast it starts.
    fn name(&mut self, token: &Token, is_default: bool) -> Result<Expr> {
        let (scope, in_struct) = self.scopes[self.scopes.len() - 1];
        let name = &*token.text;
        let missing = |body: &Self| {
            let of = match scope {
                Outer::Struct(id) => body.lib.structure(id).name.clone(),
                Outer::Class(id) => body.lib.class(id).name.clone(),
                _ => body.lib.class(body.me).name.clone(),
            };
            body.c.fail(token.start, &format!("{of} has no {name}"))
        };
        let Some(symbol) = self.lib.member(scope, name, false) else {
            if is_default {
                return missing(self);
            }
            if let Some(id) = self.lib.find_const(name) {
                return Ok(Expr::symbol(
                    Symbol::Const(id),
                    name,
                    token.start,
                    token.end,
                ));
            }
            let of = self.lib.find_type(name).filter(|_| self.is_free());
            let Some(of) = of else { return missing(self) };
            if let Type::Enum(id) = of
                && self.c.take_sign(".")
            {
                let value = self.c.need_word("the enum's value")?;
                return self.enum_value(id, &value);
            }
            if !self.c.take_sign("(") {
                return self
                    .c
                    .fail(self.c.place(), &format!("{name} is a type, not a value"));
            }
            return self.cast_to(of, token.start);
        };
        // A variable may have its type's name, and only the type holds values by name.
        if let Symbol::Var(var) = symbol
            && matches!(self.lib.var(var).of, Type::Byte | Type::Enum(_))
            && !is_default
            && self.is_free()
            && let Some(id) = self.lib.find_enum(name)
            && self.c.take_sign(".")
        {
            let value = self.c.need_word("the enum's value")?;
            return self.enum_value(id, &value);
        }
        let holder = match symbol {
            Symbol::Var(var) => self.lib.var(var).outer,
            _ => Outer::None,
        };
        if in_struct && !matches!(holder, Outer::Struct(_)) {
            return missing(self);
        }
        if is_default && (matches!(holder, Outer::Func(_)) || !matches!(symbol, Symbol::Var(_))) {
            return self
                .c
                .fail(token.start, &format!("{name} has no default value"));
        }
        let mut found = Expr::symbol(symbol, name, token.start, token.end);
        if let Node::Symbol { default, .. } = &mut found.node {
            *default = is_default;
        }
        Ok(found)
    }

    fn enum_value(&self, id: EnumId, value: &Token) -> Result<Expr> {
        let known = self.lib.enumeration(id);
        let at = known
            .values
            .iter()
            .position(|known| known.eq_ignore_ascii_case(&value.text));
        match at {
            Some(at) => Ok(Expr::symbol(
                Symbol::Value(id, at as u8),
                &value.text,
                value.start,
                value.end,
            )),
            None => self.c.fail(
                value.start,
                &format!("{} has no value {}", known.name, value.text),
            ),
        }
    }

    /// Reads a cast past its bracket.
    fn cast_to(&mut self, to: Type, start: usize) -> Result<Expr> {
        let Some(mut value) = self.expression()? else {
            return self.c.fail(self.c.place(), "a value is missing");
        };
        self.c.need_sign(")")?;
        let end = self.c.place();
        let from = self.of(&value);
        if from.as_ref().is_some_and(|from| to.is(from)) {
            return Ok(value);
        }
        if let (Type::Class(a), Some(Type::Class(b))) = (&to, &from) {
            let interface = self.lib.class(*a).interface || self.lib.class(*b).interface;
            if !interface && !self.lib.is_a(*a, *b) && !self.lib.is_a(*b, *a) {
                let what = format!(
                    "a {} is never a {}",
                    self.show(from.as_ref()),
                    self.show(Some(&to))
                );
                return self.c.fail(start, &what);
            }
            return Ok(Expr::new(Node::Cast(to, Box::new(value)), start, end));
        }
        if let (Type::StringRef, Node::Int(_, number)) = (&to, &mut value.node) {
            *number = Number::Int;
        }
        let Some(cast) = self.lib.cast(&to, self.of(&value).as_ref()) else {
            let what = format!(
                "a {} cannot become a {}",
                self.show(from.as_ref()),
                self.show(Some(&to))
            );
            return self.c.fail(start, &what);
        };
        Ok(Expr::new(
            Node::Convert(cast.code, to, Box::new(value)),
            start,
            end,
        ))
    }
}

fn up(symbol: Symbol, name: &Token) -> Expr {
    let mut found = Expr::symbol(symbol, &name.text, name.start, name.end);
    if let Node::Symbol { up, .. } = &mut found.node {
        *up = true;
    }
    found
}
