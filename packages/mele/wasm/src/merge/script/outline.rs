//! Reads what a script declares: a class, or one member of a class.

use std::ops::Range;

use super::Result;
use super::lex::{Kind, Source, Token};
use super::library::{default_precedence, flags::*, operator_sign};
use super::tree::{Expr, Node, Number, TypeName};

/// Walks some tokens of a script.
pub struct Cursor<'s> {
    pub source: &'s Source,
    pub at: usize,
    end: usize,
    stop: Token,
}

impl<'s> Cursor<'s> {
    pub fn new(source: &'s Source, range: Range<usize>) -> Self {
        let last = if range.is_empty() {
            0
        } else {
            source.tokens[range.end - 1].end
        };
        let stop = Token {
            kind: Kind::End,
            text: String::new(),
            start: last,
            end: last,
        };
        Self {
            source,
            at: range.start,
            end: range.end,
            stop,
        }
    }

    pub fn whole(source: &'s Source) -> Self {
        Self::new(source, 0..source.tokens.len() - 1)
    }

    pub fn peek(&self, ahead: usize) -> &Token {
        if self.at + ahead < self.end {
            &self.source.tokens[self.at + ahead]
        } else {
            &self.stop
        }
    }

    pub fn now(&self) -> &Token {
        self.peek(0)
    }

    pub fn before(&self) -> &Token {
        &self.source.tokens[self.at.saturating_sub(1)]
    }

    pub fn place(&self) -> usize {
        self.now().start
    }

    pub fn at_end(&self) -> bool {
        self.at >= self.end
    }

    pub fn fail<T>(&self, at: usize, what: &str) -> Result<T> {
        Err(format!("line {}: {what}", self.source.line(at)))
    }

    pub fn is_sign(&self, sign: &str) -> bool {
        self.now().kind == Kind::Sign && self.now().text == sign
    }

    /// Whether a word is next. A text or a name in quotes counts as Mod
    /// Manager counts it.
    pub fn is_word(&self, word: &str) -> bool {
        self.now().kind != Kind::End && self.now().text.eq_ignore_ascii_case(word)
    }

    pub fn take_sign(&mut self, sign: &str) -> bool {
        let is = self.is_sign(sign);
        self.at += usize::from(is);
        is
    }

    pub fn take_word(&mut self, word: &str) -> bool {
        let is = self.is_word(word);
        self.at += usize::from(is);
        is
    }

    pub fn take(&mut self, kind: Kind) -> Option<Token> {
        let is = self.now().kind == kind;
        let token = is.then(|| self.now().clone());
        self.at += usize::from(is);
        token
    }

    pub fn need_sign(&mut self, sign: &str) -> Result {
        if self.take_sign(sign) {
            return Ok(());
        }
        let found = if self.at_end() {
            "the end"
        } else {
            &self.now().text
        };
        self.fail(self.place(), &format!("{sign} is missing before {found}"))
    }

    pub fn need_word(&mut self, what: &str) -> Result<Token> {
        match self.take(Kind::Word) {
            Some(word) => Ok(word),
            None => self.fail(self.place(), &format!("{what} is missing")),
        }
    }

    /// The tokens up to the bracket that closes the block, which is taken
    /// too.
    fn scope(&mut self) -> Result<Scope> {
        let start = self.at;
        let mut deep = 1;
        while !self.at_end() {
            deep += i32::from(self.is_sign("{")) - i32::from(self.is_sign("}"));
            if deep == 0 {
                let tokens = start..self.at;
                let from = self.source.tokens[start].start;
                let to = self.place();
                self.at += 1;
                return Ok(Scope {
                    tokens,
                    start: from,
                    end: to,
                });
            }
            self.at += 1;
        }
        self.fail(self.stop.start, "a block has no end")
    }

    pub fn type_name(&mut self) -> Result<Option<TypeName>> {
        if self.take_word("array") {
            self.need_sign("<")?;
            let Some(inner) = self.type_name()? else {
                return self.fail(self.place(), "what the array holds is missing");
            };
            if matches!(inner, TypeName::Array(_)) {
                return self.fail(self.place(), "an array cannot hold arrays");
            }
            self.need_sign(">")?;
            return Ok(Some(TypeName::Array(Box::new(inner))));
        }
        if self.take_word("delegate") {
            self.need_sign("<")?;
            let mut path = self.need_word("the delegate's function")?.text;
            while self.take_sign(".") {
                path = format!("{path}.{}", self.need_word("the delegate's function")?.text);
            }
            self.need_sign(">")?;
            return Ok(Some(TypeName::Delegate(path)));
        }
        if self.take_word("class") {
            if !self.take_sign("<") {
                return Ok(Some(TypeName::ClassOf("Object".into())));
            }
            let class = self.need_word("the class")?.text;
            self.need_sign(">")?;
            return Ok(Some(TypeName::ClassOf(class)));
        }
        let Some(word) = self.take(Kind::Word) else {
            return Ok(None);
        };
        if self.take_sign(".") {
            let of = self.need_word("the type")?.text;
            return Ok(Some(TypeName::Of(word.text, of)));
        }
        Ok(Some(TypeName::Word(word.text)))
    }

    /// A value written out: none when something else is next.
    pub fn literal(&mut self) -> Result<Option<Expr>> {
        let token = self.now().clone();
        let bad = |cursor: &Self| cursor.fail(token.start, &format!("{} is no number", token.text));
        let node = match token.kind {
            Kind::Int => match token.text.parse() {
                Ok(value) => Node::Int(value, Number::Int),
                Err(_) => return bad(self),
            },
            Kind::Float => match token.text.parse() {
                Ok(value) => Node::Float(value),
                Err(_) => return bad(self),
            },
            Kind::Text => Node::Text(token.text.clone()),
            Kind::Name => Node::Name(token.text.clone()),
            Kind::StringRef => match token.text.parse() {
                Ok(value) => Node::StringRef(value),
                Err(_) => return bad(self),
            },
            _ if self.is_word("true") => Node::Bool(true),
            _ if self.is_word("false") => Node::Bool(false),
            _ if self.is_word("none") => Node::None { delegate: false },
            Kind::Word if self.peek(1).kind == Kind::Sign && self.peek(1).text == "(" => {
                let vector = self.is_word("vect");
                if !vector && !self.is_word("rot") {
                    return Ok(None);
                }
                self.at += 2;
                let start = token.end;
                let mut parts = [0.0_f64; 3];
                for (i, part) in parts.iter_mut().enumerate() {
                    if i > 0 {
                        self.need_sign(",")?;
                    }
                    let minus = self.take_sign("-");
                    let number = self
                        .take(Kind::Int)
                        .or_else(|| if vector { self.take(Kind::Float) } else { None });
                    let number = number.and_then(|token| token.text.parse::<f64>().ok());
                    let Some(number) = number else {
                        return self.fail(self.place(), "a number is missing");
                    };
                    *part = if minus { -number } else { number };
                }
                self.need_sign(")")?;
                let node = if vector {
                    Node::Vector(parts.map(|part| part as f32))
                } else {
                    Node::Rotator(parts.map(|part| part as i32))
                };
                return Ok(Some(Expr::new(node, start, self.before().end)));
            }
            _ => return Ok(None),
        };
        self.at += 1;
        Ok(Some(Expr::new(node, token.start, token.end)))
    }

    fn constant(&mut self) -> Result<Expr> {
        let minus = self.take_sign("-");
        let Some(mut value) = self.literal()? else {
            return self.fail(self.place(), "a value is missing");
        };
        if minus {
            value.node = match value.node {
                Node::Int(value, number) => Node::Int(-value, number),
                Node::Float(value) => Node::Float(-value),
                _ => return self.fail(value.start, "only a number has a sign"),
            };
        }
        Ok(value)
    }
}

/// Reads the value of a constant.
pub fn constant(text: &str) -> Result<Expr> {
    let source = Source::read(text)?;
    Cursor::whole(&source).constant()
}

/// The inside of a block: its tokens, and where it lies in the script.
#[derive(Clone, Debug)]
pub struct Scope {
    pub tokens: Range<usize>,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug)]
pub struct VarDecl {
    pub name: String,
    pub of: TypeName,
    pub flags: u64,
    pub count: i32,
    pub category: Option<String>,
    pub start: usize,
    /// What an optional parameter stands for when it is left out.
    pub default: Option<Range<usize>>,
}

#[derive(Clone, Debug)]
pub struct FuncDecl {
    pub name: String,
    pub flags: u32,
    pub native: u16,
    pub precedence: u8,
    pub friendly: Option<String>,
    pub result: Option<(TypeName, u64)>,
    pub parameters: Vec<VarDecl>,
    pub body: Option<Scope>,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug)]
pub struct StructDecl {
    pub name: String,
    pub parent: Option<String>,
    pub flags: u32,
    pub vars: Vec<VarDecl>,
    pub structs: Vec<StructDecl>,
    pub defaults: Option<Scope>,
}

#[derive(Clone, Debug)]
pub struct EnumDecl {
    pub name: String,
    pub values: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct StateDecl {
    pub name: String,
    pub parent: Option<String>,
    pub flags: u32,
    pub ignores: u64,
    pub funcs: Vec<FuncDecl>,
    pub body: Scope,
}

#[derive(Clone, Debug, Default)]
pub struct ClassDecl {
    pub name: String,
    pub parent: String,
    pub within: Option<String>,
    pub flags: u32,
    pub config: String,
    pub interfaces: Vec<String>,
    pub vars: Vec<VarDecl>,
    pub structs: Vec<StructDecl>,
    pub enums: Vec<EnumDecl>,
    /// Each with its value as it is written.
    pub consts: Vec<(String, String)>,
    pub funcs: Vec<FuncDecl>,
    pub states: Vec<StateDecl>,
    pub defaults: Option<Scope>,
    pub replication: Option<Scope>,
}

pub enum Member {
    Class,
    Var(VarDecl),
    Struct(StructDecl),
    Enum(EnumDecl),
    Const,
    Func(FuncDecl),
    State(StateDecl),
    Defaults,
}

/// The functions the engine asks for by number.
pub const PROBES: [&str; 64] = [
    "UnusedProbe0",
    "Destroyed",
    "GainedChild",
    "LostChild",
    "UnusedProbe4",
    "UnusedProbe5",
    "Trigger",
    "UnTrigger",
    "Timer",
    "HitWall",
    "Falling",
    "Landed",
    "PhysicsVolumeChange",
    "Touch",
    "UnTouch",
    "Bump",
    "BeginState",
    "EndState",
    "BaseChange",
    "Attach",
    "Detach",
    "UnusedProbe21",
    "UnusedProbe22",
    "UnusedProbe23",
    "UnusedProbe24",
    "UnusedProbe25",
    "UnusedProbe26",
    "EncroachingOn",
    "EncroachedBy",
    "PoppedState",
    "HeadVolumeChange",
    "PostTouch",
    "PawnEnteredVolume",
    "MayFall",
    "PushedState",
    "PawnLeavingVolume",
    "Tick",
    "PlayerTick",
    "ModifyVelocity",
    "UnusedProbe39",
    "SeePlayer",
    "EnemyNotVisible",
    "HearNoise",
    "UpdateEyeHeight",
    "SeeMonster",
    "__MISSINGPROBE",
    "SpecialHandling",
    "BotDesireability",
    "NotifyBump",
    "NotifyPhysicsVolumeChange",
    "UnusedProbe50",
    "NotifyHeadVolumeChange",
    "NotifyLanded",
    "NotifyHitWall",
    "UnusedProbe54",
    "PreBeginPlay",
    "UnusedProbe56",
    "PostBeginPlay",
    "UnusedProbe58",
    "PhysicsChangedFor",
    "ActorEnteredVolume",
    "ActorLeavingVolume",
    "UnusedProbe62",
    "All",
];

/// The words before a variable's type, and what each sets.
const VAR_WORDS: [(&str, u64); 43] = [
    ("const", 0x2),
    ("config", 0x4000),
    ("globalconfig", 0x44000),
    ("instanced", 0x80008),
    ("editinline", 0x80000),
    ("localized", 0x8002),
    ("privatewrite", 0x40_0000_0000),
    ("protectedwrite", 0x80_0000_0000),
    ("editconst", 0x20000),
    ("edithide", 0x200_0000_0000),
    ("edittextbox", 0x400_0000_0000),
    ("input", 0x4),
    ("transient", 0x2000),
    ("native", 0x1000),
    ("noexport", 0x80_0000),
    ("duplicatetransient", 0x20_0000),
    ("noimport", 0x100_0000),
    ("out", 0x100),
    ("export", 0x8),
    ("editinlineuse", 0x1000_0000),
    ("noclear", 0x200_0000),
    ("editfixedsize", 0x40),
    ("repnotify", 0x1_0000_0000),
    ("repretry", 0x20_0000_0000),
    ("interp", 0x2_0000_0001),
    ("nontransactional", 0x4_0000_0000),
    ("deprecated", 0x2000_0000),
    ("skip", 0x200),
    ("coerce", 0x800),
    ("optional", 0x10),
    ("init", 0x10_0000),
    ("databinding", 0x4000_0000),
    ("editoronly", 0x8_0000_0000),
    ("notforconsole", 0x10_0000_0000),
    ("archetype", 0x100_0000_0000),
    ("serializetext", 0x8000_0000),
    ("crosslevelactive", 0x2000_0000_0000),
    ("crosslevelpassive", 0x1000_0000_0000),
    ("rsxstorage", 0x1_0000_0000_0000),
    ("biodynamicload", 0x80_0000_0000_0000),
    ("loadforcooking", 0x100_0000_0000_0000),
    ("biononship", 0x200_0000_0000_0000),
    ("bioignorepropertyadd", 0x400_0000_0000_0000),
];
const VAR_WORDS_MORE: [(&str, u64); 5] = [
    ("sortbarrier", 0x800_0000_0000_0000),
    ("clearcrosslevel", 0x1000_0000_0000_0000),
    ("biosave", 0x2000_0000_0000_0000),
    ("bioexpanded", 0x4000_0000_0000_0000),
    ("bioautogrow", 0x8000_0000_0000_0000),
];

const CLASS_WORDS: [(&str, u32); 14] = [
    ("native", 0x80),
    ("nativeonly", 0x2000_0000),
    ("noexport", 0x100),
    ("editinlinenew", 0x1000),
    ("placeable", 0x200),
    ("hidedropdown", 0x400_0000),
    ("nativereplication", 0x800),
    ("perobjectconfig", 0x400),
    ("abstract", 0x1),
    ("deprecated", 0x200_0000),
    ("transient", 0x8),
    ("safereplace", 0x40),
    ("hidden", 0x100_0000),
    ("collapsecategories", 0x2000),
];

const STRUCT_WORDS: [(&str, u32); 8] = [
    ("native", 0x1),
    ("export", 0x2),
    ("transient", 0x8),
    ("atomic", 0x10),
    ("immutable", 0x30),
    ("immutablewhencooked", 0x180),
    ("strictconfig", 0x40),
    ("unkstructflag", 0x20000),
];

const FUNC_WORDS: [(&str, u32); 14] = [
    ("event", EVENT),
    ("delegate", DELEGATE),
    ("static", STATIC),
    ("simulated", 0x100),
    ("iterator", ITERATOR),
    ("singular", 0x20),
    ("latent", LATENT),
    ("exec", 0x200),
    ("final", FINAL),
    ("server", 0x20_0040),
    ("client", 0x100_0140),
    ("reliable", 0x80),
    ("private", PRIVATE | FINAL),
    ("protected", 0x80000),
];

pub struct Outline<'s> {
    pub cursor: Cursor<'s>,
}

impl<'s> Outline<'s> {
    pub fn new(source: &'s Source) -> Self {
        Self {
            cursor: Cursor::whole(source),
        }
    }

    /// Reads the one declaration a script holds.
    pub fn member(&mut self) -> Result<Member> {
        let is = |word: &str| self.cursor.is_word(word);
        if is("class") {
            return Ok(Member::Class);
        }
        if is("var") {
            return self.var().map(Member::Var);
        }
        if is("struct") {
            return self.structure().map(Member::Struct);
        }
        if is("enum") {
            return self.enumeration().map(Member::Enum);
        }
        if is("const") {
            return Ok(Member::Const);
        }
        if is("defaultproperties") || is("properties") {
            return Ok(Member::Defaults);
        }
        if self.starts_state() {
            return self.state().map(Member::State);
        }
        match self.func()? {
            Some(func) => Ok(Member::Func(func)),
            None => {
                let what = format!("nothing starts with {}", self.cursor.now().text);
                self.cursor.fail(self.cursor.place(), &what)
            }
        }
    }

    pub fn class(&mut self) -> Result<ClassDecl> {
        let c = &mut self.cursor;
        if !c.take_word("class") {
            return c.fail(c.place(), "a class is missing");
        }
        let mut class = ClassDecl {
            name: c.need_word("the class's name")?.text,
            parent: "Object".into(),
            within: Some("Object".into()),
            flags: 0x12,
            config: "None".into(),
            ..ClassDecl::default()
        };
        if c.take_word("extends") {
            class.parent = c.need_word("the class it extends")?.text;
        }
        if c.take_word("within") {
            class.within = Some(c.need_word("the class it lies in")?.text);
        }
        while c.now().kind == Kind::Word {
            if let Some((_, flags)) = CLASS_WORDS.iter().find(|(word, _)| c.is_word(word)) {
                class.flags |= flags;
                c.at += 1;
            } else if c.take_word("config") {
                class.flags |= CLASS_CONFIG;
                c.need_sign("(")?;
                class.config = c.need_word("the settings file")?.text;
                c.need_sign(")")?;
            } else if c.take_word("implements") {
                c.need_sign("(")?;
                while let Some(name) = c.take(Kind::Word) {
                    class.interfaces.push(name.text);
                    if !c.take_sign(",") {
                        break;
                    }
                }
                c.need_sign(")")?;
            } else {
                let what = format!("{} says nothing of a class", c.now().text);
                return c.fail(c.place(), &what);
            }
        }
        if class.flags & 0x180 == 0x80 {
            class.flags |= 0x800_0000;
        }
        c.need_sign(";")?;
        while !self.cursor.at_end() {
            let is = |word: &str| self.cursor.is_word(word);
            if is("var") {
                class.vars.push(self.var()?);
            } else if is("struct") {
                class.structs.push(self.structure()?);
                self.cursor.take_sign(";");
            } else if is("enum") {
                class.enums.push(self.enumeration()?);
                self.cursor.take_sign(";");
            } else if is("const") {
                class.consts.push(self.constant()?);
                self.cursor.take_sign(";");
            } else if is("replication") {
                self.cursor.at += 1;
                self.cursor.need_sign("{")?;
                class.replication = Some(self.cursor.scope()?);
            } else if is("defaultproperties") {
                self.cursor.at += 1;
                self.cursor.need_sign("{")?;
                class.defaults = Some(self.cursor.scope()?);
            } else if self.starts_state() {
                class.states.push(self.state()?);
            } else if let Some(func) = self.func()? {
                class.funcs.push(func);
            } else {
                let what = format!("{} belongs to no class", self.cursor.now().text);
                return self.cursor.fail(self.cursor.place(), &what);
            }
        }
        Ok(class)
    }

    fn constant(&mut self) -> Result<(String, String)> {
        let c = &mut self.cursor;
        c.at += 1;
        let name = c.need_word("the constant's name")?.text;
        c.need_sign("=")?;
        let mut value = String::new();
        while !c.at_end() && !c.is_sign(";") {
            let text = &c.now().text;
            match c.now().kind {
                Kind::Name => value.push_str(&format!("'{text}'")),
                Kind::Text => value.push_str(&format!("\"{text}\"")),
                Kind::StringRef => value.push_str(&format!("${text}")),
                _ => value.push_str(text),
            }
            c.at += 1;
        }
        Ok((name, value))
    }

    fn var_words(&mut self) -> u64 {
        let mut flags = 0;
        while let Some((_, flag)) = VAR_WORDS
            .iter()
            .chain(&VAR_WORDS_MORE)
            .find(|(word, _)| self.cursor.now().kind == Kind::Word && self.cursor.is_word(word))
        {
            flags |= flag;
            self.cursor.at += 1;
        }
        flags
    }

    /// Reads a name, and how many values it holds.
    fn var_name(&mut self) -> Result<(String, i32, usize)> {
        let c = &mut self.cursor;
        let name = c.need_word("the variable's name")?;
        if name.text.eq_ignore_ascii_case("None") {
            return c.fail(name.start, "None names no variable");
        }
        let mut count = 1;
        if c.take_sign("[") {
            let number = c.take(Kind::Int).and_then(|token| token.text.parse().ok());
            let Some(number) = number else {
                return c.fail(c.place(), "a number is missing");
            };
            count = number;
            c.need_sign("]")?;
        }
        Ok((name.text, count, name.start))
    }

    pub fn var(&mut self) -> Result<VarDecl> {
        let start = self.cursor.place();
        self.cursor.at += 1;
        let mut category = None;
        if self.cursor.take_sign("(") {
            category = self.cursor.take(Kind::Word).map(|word| word.text);
            self.cursor.need_sign(")")?;
        }
        let mut flags = self.var_words();
        if flags & (COERCE | OPTIONAL | OUT | SKIP) != 0 {
            return self
                .cursor
                .fail(start, "only a parameter is out, coerce, optional or skip");
        }
        if category.is_some() {
            flags |= EDITABLE;
        }
        let Some(of) = self.cursor.type_name()? else {
            return self.cursor.fail(start, "the variable's type is missing");
        };
        let (name, count, _) = self.var_name()?;
        self.cursor.need_sign(";")?;
        Ok(VarDecl {
            name,
            of,
            flags,
            count,
            category,
            start,
            default: None,
        })
    }

    fn structure(&mut self) -> Result<StructDecl> {
        let c = &mut self.cursor;
        c.at += 1;
        let mut flags = 0;
        while let Some((_, flag)) = STRUCT_WORDS.iter().find(|(word, _)| c.is_word(word)) {
            flags |= flag;
            c.at += 1;
        }
        let name = c.need_word("the struct's name")?.text;
        let parent = if c.take_word("extends") {
            Some(c.need_word("the struct it extends")?.text)
        } else {
            None
        };
        c.need_sign("{")?;
        let mut known = StructDecl {
            name,
            parent,
            flags,
            vars: Vec::new(),
            structs: Vec::new(),
            defaults: None,
        };
        while !self.cursor.at_end() && !self.cursor.is_sign("}") {
            if self.cursor.is_word("struct") {
                known.structs.push(self.structure()?);
                self.cursor.need_sign(";")?;
            } else if self.cursor.is_word("var") {
                known.vars.push(self.var()?);
            } else if self.cursor.is_word("structdefaultproperties") && known.defaults.is_none() {
                self.cursor.at += 1;
                self.cursor.need_sign("{")?;
                known.defaults = Some(self.cursor.scope()?);
            } else {
                let what = format!("{} belongs to no struct", self.cursor.now().text);
                return self.cursor.fail(self.cursor.place(), &what);
            }
        }
        self.cursor.need_sign("}")?;
        Ok(known)
    }

    fn enumeration(&mut self) -> Result<EnumDecl> {
        let c = &mut self.cursor;
        c.at += 1;
        let name = c.need_word("the enum's name")?.text;
        c.need_sign("{")?;
        let mut values = Vec::new();
        loop {
            values.push(c.need_word("a value of the enum")?.text);
            if !c.take_sign(",") && !c.is_sign("}") {
                return c.fail(c.place(), "a , is missing in the enum");
            }
            if c.take_sign("}") {
                break;
            }
        }
        if values.len() > 254 {
            return c.fail(c.place(), "an enum holds 254 values at most");
        }
        Ok(EnumDecl { name, values })
    }

    fn starts_state(&self) -> bool {
        let c = &self.cursor;
        let next =
            |word: &str| c.peek(1).kind != Kind::End && c.peek(1).text.eq_ignore_ascii_case(word);
        c.is_word("state")
            || c.is_word("auto")
            || c.is_word("simulated") && (next("auto") || next("state"))
    }

    fn state(&mut self) -> Result<StateDecl> {
        let c = &mut self.cursor;
        let mut flags = 0;
        loop {
            if c.take_word("simulated") {
                flags |= 4;
            } else if c.take_word("auto") {
                flags |= 2;
            } else {
                break;
            }
        }
        if !c.take_word("state") {
            return c.fail(c.place(), "a state is missing");
        }
        if c.take_sign("(") {
            c.need_sign(")")?;
            flags |= 1;
        }
        let name = c.need_word("the state's name")?.text;
        let parent = if c.take_word("extends") {
            Some(c.need_word("the state it extends")?.text)
        } else {
            None
        };
        c.need_sign("{")?;
        let mut ignores = u64::MAX;
        if c.take_word("ignores") {
            loop {
                let word = c.need_word("the function to ignore")?;
                let Some(bit) = PROBES.iter().position(|probe| *probe == word.text) else {
                    return c.fail(word.start, &format!("{} cannot be ignored", word.text));
                };
                ignores &= !(1 << bit);
                if !c.take_sign(",") {
                    break;
                }
            }
            c.need_sign(";")?;
        }
        let mut funcs = Vec::new();
        while let Some(func) = self.func()? {
            if func.flags & STATIC != 0 {
                return self
                    .cursor
                    .fail(func.start, "a state has no static function");
            }
            funcs.push(func);
        }
        let body = self.cursor.scope()?;
        self.cursor.need_sign(";")?;
        Ok(StateDecl {
            name,
            parent,
            flags,
            ignores,
            funcs,
            body,
        })
    }

    /// Reads a function; none when something else is next.
    pub fn func(&mut self) -> Result<Option<FuncDecl>> {
        let back = self.cursor.at;
        let start = self.cursor.place();
        let mut flags = 0;
        let mut native = 0;
        let mut precedence = 0;
        let mut after = false;
        let mut unreliable = false;
        let number = |c: &mut Cursor<'s>| -> Result<Option<i32>> {
            if !c.take_sign("(") {
                return Ok(None);
            }
            let number = c.take(Kind::Int).and_then(|token| token.text.parse().ok());
            let Some(number) = number else {
                return c.fail(c.place(), "a number is missing");
            };
            c.need_sign(")")?;
            Ok(Some(number))
        };
        while self.cursor.now().kind == Kind::Word {
            let c = &mut self.cursor;
            if let Some((_, flag)) = FUNC_WORDS.iter().find(|(word, _)| c.is_word(word)) {
                flags |= flag;
                c.at += 1;
            } else if c.take_word("public") {
                flags |= 0x20000;
            } else if c.take_word("unreliable") {
                unreliable = true;
            } else if c.take_word("operator") {
                flags |= OPERATOR;
                precedence = number(c)?.unwrap_or(0) as u8;
            } else if c.take_word("postoperator") {
                flags |= OPERATOR;
                after = true;
            } else if c.take_word("preoperator") {
                flags |= OPERATOR | PREFIX;
            } else if c.take_word("native") {
                flags |= FUNC_NATIVE;
                native = number(c)?.unwrap_or(0) as u16;
            } else {
                break;
            }
        }
        let is_func = self.cursor.take_word("function");
        if flags & OPERATOR == 0 && !is_func {
            self.cursor.at = back;
            return Ok(None);
        }
        let wrong = if flags & FUNC_NATIVE == 0 && flags & (LATENT | ITERATOR) != 0 {
            Some("only a native function is latent or an iterator")
        } else if native > 0 && flags & FINAL == 0 {
            Some("a function with a number must be final")
        } else if flags & FUNC_NET != 0 && (flags & (0x200 | STATIC) != 0) {
            Some("a function sent over the network is neither exec nor static")
        } else if (flags & FUNC_NET != 0) != (unreliable || flags & 0x80 != 0)
            || unreliable && flags & 0x80 != 0
        {
            Some("a function sent over the network is either reliable or unreliable")
        } else if flags & OPERATOR != 0 && flags & (STATIC | FINAL) != STATIC | FINAL {
            Some("an operator must be static and final")
        } else {
            None
        };
        if let Some(wrong) = wrong {
            return self.cursor.fail(start, wrong);
        }
        let coerce = self.cursor.take_word("coerce");
        let after_words = self.cursor.at;
        let mut result = self.cursor.type_name()?;
        if result.is_none() {
            return self
                .cursor
                .fail(self.cursor.place(), "the function's name is missing");
        }
        let (mut name, mut friendly) = (String::new(), None);
        let mut sign = None;
        if flags & OPERATOR != 0 {
            let c = &mut self.cursor;
            if let Some(word) = c.take(Kind::Word) {
                name = word.text;
            } else {
                let shift = c.is_sign(">") && c.peek(1).text == ">";
                let text = if shift {
                    ">>".into()
                } else {
                    c.now().text.clone()
                };
                c.at += 1 + usize::from(shift);
                sign = Some(text);
            }
        } else if let Some(word) = self.cursor.take(Kind::Word) {
            name = word.text;
        } else {
            // What was taken for a type is the name.
            self.cursor.at = after_words;
            result = None;
            name = self.cursor.need_word("the function's name")?.text;
        }
        if coerce && result.is_none() {
            return self
                .cursor
                .fail(start, "a function that gives nothing coerces nothing");
        }
        self.cursor.need_sign("(")?;
        let mut parameters: Vec<VarDecl> = Vec::new();
        while !self.cursor.is_sign(")") {
            let parameter = self.parameter()?;
            let optional = |p: &VarDecl| p.flags & OPTIONAL != 0;
            if parameters.last().is_some_and(optional) && !optional(&parameter) {
                return self
                    .cursor
                    .fail(parameter.start, "an optional parameter must come last");
            }
            parameters.push(parameter);
            if !self.cursor.take_sign(",") && !self.cursor.is_sign(")") {
                return self.cursor.fail(self.cursor.place(), "a , is missing");
            }
        }
        if flags & OPERATOR != 0 {
            let count = if after || flags & PREFIX != 0 {
                1..=1
            } else {
                1..=2
            };
            if !count.contains(&parameters.len()) {
                return self
                    .cursor
                    .fail(start, "an operator takes one value, or two");
            }
            (name, friendly, precedence) =
                self.operator_name(name, sign, &parameters, flags, precedence, start)?;
        }
        if parameters.iter().any(|p| p.flags & OPTIONAL != 0) {
            flags |= HAS_OPTIONAL;
        }
        if parameters.iter().any(|p| p.flags & OUT != 0) {
            flags |= HAS_OUT;
        }
        self.cursor.need_sign(")")?;
        let mut body = None;
        if !self.cursor.take_sign(";") {
            self.cursor.need_sign("{")?;
            body = Some(self.cursor.scope()?);
            flags |= DEFINED;
        }
        let coerced = if coerce { COERCE } else { 0 };
        Ok(Some(FuncDecl {
            name,
            flags,
            native,
            precedence,
            friendly,
            result: result.map(|of| (of, PARAMETER | OUT | RETURN | coerced)),
            parameters,
            body,
            start,
            end: self.cursor.before().end,
        }))
    }

    fn operator_name(
        &self,
        name: String,
        sign: Option<String>,
        parameters: &[VarDecl],
        flags: u32,
        precedence: u8,
        start: usize,
    ) -> Result<(String, Option<String>, u8)> {
        if let Some((verbose, _)) = name.split_once('_') {
            let sign = operator_sign(verbose).map_or(verbose, |sign| sign);
            return Ok((name.clone(), Some(sign.to_owned()), precedence));
        }
        let written = sign.unwrap_or_else(|| name.clone());
        let mut precedence = precedence;
        if parameters.len() == 2 && precedence == 0 {
            precedence = default_precedence(&written);
        }
        let verbose = VERBOSE
            .iter()
            .find(|verbose| operator_sign(verbose) == Some(&*written));
        let mut full = match verbose {
            Some(verbose) => format!("{verbose}_"),
            None if !name.is_empty() => format!("{name}_"),
            None => {
                return self
                    .cursor
                    .fail(start, &format!("{written} is no operator"));
            }
        };
        if flags & PREFIX != 0 {
            full.push_str("Pre");
        }
        for parameter in parameters {
            full.push_str(&operand_name(&parameter.of));
        }
        if parameters.len() == 2 && precedence > 0 {
            full.push_str(&format!("_{precedence}"));
        }
        Ok((full, Some(written), precedence))
    }

    fn parameter(&mut self) -> Result<VarDecl> {
        let at = self.cursor.place();
        let flags = self.var_words();
        let known = COERCE | OPTIONAL | OUT | SKIP | COMPONENT | CONST | 0x10_0000;
        if flags & !known != 0 {
            return self
                .cursor
                .fail(at, "a word here says nothing of a parameter");
        }
        let Some(of) = self.cursor.type_name()? else {
            return self.cursor.fail(at, "the parameter's type is missing");
        };
        let (name, count, start) = self.var_name()?;
        if name.eq_ignore_ascii_case("ReturnValue") {
            return self.cursor.fail(start, "ReturnValue is taken");
        }
        let mut default = None;
        if self.cursor.take_sign("=") {
            if flags & (OPTIONAL | OUT) != OPTIONAL {
                return self
                    .cursor
                    .fail(start, "only an optional parameter has a value here");
            }
            let from = self.cursor.at;
            let mut deep = 0;
            while !self.cursor.at_end() {
                if deep == 0 && (self.cursor.is_sign(")") || self.cursor.is_sign(",")) {
                    break;
                }
                deep += i32::from(self.cursor.is_sign("(")) - i32::from(self.cursor.is_sign(")"));
                self.cursor.at += 1;
            }
            if from == self.cursor.at {
                return self.cursor.fail(start, "the parameter's value is missing");
            }
            default = Some(from..self.cursor.at);
        }
        Ok(VarDecl {
            name,
            of,
            flags: flags | PARAMETER,
            count,
            category: None,
            start,
            default,
        })
    }
}

const VERBOSE: [&str; 37] = [
    "AddEqual",
    "SubtractEqual",
    "MultiplyEqual",
    "DivideEqual",
    "EqualEqual",
    "NotEqual",
    "ComplementEqual",
    "Less",
    "LessEqual",
    "Greater",
    "GreaterEqual",
    "AddAdd",
    "SubtractSubtract",
    "Subtract",
    "Add",
    "Multiply",
    "Divide",
    "MultiplyMultiply",
    "Percent",
    "AndAnd",
    "OrOr",
    "XorXor",
    "Concat",
    "ConcatEqual",
    "At",
    "AtEqual",
    "Complement",
    "And",
    "Or",
    "Xor",
    "GreaterGreater",
    "LessLess",
    "Not",
    "GreaterGreaterGreater",
    "Dot",
    "Cross",
    "ClockwiseFrom",
];

fn operand_name(of: &TypeName) -> String {
    match of {
        TypeName::Array(inner) => format!("ArrayOf{}", operand_name(inner)),
        TypeName::ClassOf(class) if class == "Object" => "Class".into(),
        TypeName::ClassOf(class) => format!("Class{class}"),
        TypeName::Delegate(name) => name.clone(),
        TypeName::Of(_, word) | TypeName::Word(word) => match &**word {
            "int" => "Int",
            "float" => "Float",
            "bool" => "Bool",
            "byte" => "Byte",
            "biomask4" => "BioMask4",
            "string" => "Str",
            "stringref" => "StringRef",
            "name" => "Name",
            other => other,
        }
        .into(),
    }
}
