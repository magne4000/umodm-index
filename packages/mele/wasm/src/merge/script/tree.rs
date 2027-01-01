//! What a script is made of.

use std::rc::Rc;

macro_rules! ids {
    ($($name:ident)*) => { $(
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub struct $name(pub u32);
    )* };
}
ids!(ClassId StructId EnumId ConstId FuncId StateId VarId OpId);

/// The type of a value. A value with no type is `None`, the object or the
/// result of a function that gives nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum Type {
    Int,
    Float,
    Bool,
    Byte,
    Mask4,
    Name,
    Str,
    StringRef,
    /// What `vect(…)` and `rot(…)` give.
    Vector,
    Rotator,
    Class(ClassId),
    /// `class<…>`.
    ClassOf(ClassId),
    Struct(StructId),
    Enum(EnumId),
    /// The function it calls when nothing else is set, and whether this is
    /// that function's own name.
    Delegate(FuncId, bool),
    Array(Rc<Type>),
    /// Some values in a row.
    Fixed(Rc<Type>, i32),
}

/// A type as a script or a package names it.
#[derive(Clone, Debug)]
pub enum TypeName {
    Word(String),
    /// One with the class it is of in front, as `Object.Vector`.
    Of(String, String),
    ClassOf(String),
    Array(Box<TypeName>),
    Delegate(String),
}

/// What kind of value a type holds, as the engine's casts tell them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    None,
    Byte,
    Int,
    Bool,
    Float,
    Object,
    Name,
    Delegate,
    Interface,
    Struct,
    Vector,
    Rotator,
    Text,
    // A map comes between the two.
    StringRef = 14,
}

/// What a name stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Symbol {
    Var(VarId),
    Func(FuncId),
    State(StateId),
    Value(EnumId, u8),
    Const(ConstId),
}

/// What holds a declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outer {
    None,
    Class(ClassId),
    Struct(StructId),
    State(StateId),
    Func(FuncId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Number {
    Int,
    Byte,
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub node: Node,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug)]
pub enum Node {
    Int(i64, Number),
    Float(f32),
    Bool(bool),
    Text(String),
    Name(String),
    StringRef(i32),
    Vector([f32; 3]),
    Rotator([i32; 3]),
    /// No object; or no function, for a delegate.
    None {
        delegate: bool,
    },
    /// `Class'Path'`.
    Object(String, Type),
    /// The object whose code this is.
    Me(ClassId),
    Symbol {
        symbol: Symbol,
        name: String,
        default: bool,
        global: bool,
        up: bool,
    },
    Member(Box<Member>),
    Index(Box<[Expr; 2]>),
    Call(Box<Call>),
    Infix(OpId, Box<[Expr; 2]>),
    Prefix(OpId, Box<Expr>),
    Postfix(OpId, Box<Expr>),
    SameStruct(StructId, bool, Box<[Expr; 2]>),
    SameDelegate(bool, Box<[Expr; 2]>),
    New(Box<New>),
    Choice(Box<[Expr; 3]>, Option<Type>),
    /// To a class, or to a kind of class.
    Cast(Type, Box<Expr>),
    /// One of the engine's casts, by number.
    Convert(u8, Type, Box<Expr>),
    /// Something done to a list.
    List(Box<List>),
    /// What `foreach` walks: a list, each value, and its place.
    Walk(Box<(Expr, Expr, Option<Expr>)>),
}

#[derive(Clone, Debug)]
pub struct Member {
    pub of: Expr,
    pub inner: Expr,
    /// It goes through the class, not an object.
    pub class: bool,
    /// `of` is a struct.
    pub structure: bool,
}

#[derive(Clone, Debug)]
pub struct Call {
    pub function: Expr,
    pub arguments: Vec<Option<Expr>>,
    pub delegate: bool,
    pub interface: bool,
}

#[derive(Clone, Debug)]
pub struct New {
    pub outer: Option<Expr>,
    pub name: Option<Expr>,
    pub flags: Option<Expr>,
    pub class: Expr,
    pub template: Option<Expr>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListOp {
    Length,
    Add,
    AddItem,
    Insert,
    InsertItem,
    Remove,
    RemoveItem,
    Find,
    FindMember,
    Sort,
}

#[derive(Clone, Debug)]
pub struct List {
    pub list: Expr,
    pub op: ListOp,
    pub arguments: Vec<Expr>,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub lines: Vec<Stmt>,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub node: Action,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug)]
pub enum Action {
    Local,
    Set(Expr, Expr),
    Run(Expr),
    If(Expr, Block, Option<Block>),
    While(Expr, Block),
    For(Option<Box<Stmt>>, Expr, Option<Box<Stmt>>, Block),
    ForEach(Expr, Block),
    DoUntil(Expr, Block),
    Switch(Expr, Block),
    Case(Expr),
    Default,
    Break,
    Continue,
    Return(Option<Expr>),
    Stop,
    /// To a label, by its place in the list.
    Goto(usize),
    StateGoto(Expr),
    Assert(Expr),
    Label(usize),
}

impl Expr {
    pub fn new(node: Node, start: usize, end: usize) -> Self {
        Self { node, start, end }
    }

    pub fn symbol(symbol: Symbol, name: &str, start: usize, end: usize) -> Self {
        let name = name.to_owned();
        let node = Node::Symbol {
            symbol,
            name,
            default: false,
            global: false,
            up: false,
        };
        Self { node, start, end }
    }

    /// Whether it names a place, which can be set.
    pub fn is_place(&self) -> bool {
        matches!(
            self.node,
            Node::Symbol { .. } | Node::Me(_) | Node::Member(_) | Node::Index(_)
        )
    }

    pub fn is_length(&self) -> bool {
        matches!(&self.node, Node::List(list) if list.op == ListOp::Length)
    }

    /// A name by itself, with nothing before it.
    pub fn plain(&self) -> Option<Symbol> {
        match &self.node {
            Node::Symbol {
                symbol,
                default: false,
                ..
            } => Some(*symbol),
            _ => None,
        }
    }

    /// The declaration it ends on.
    pub fn declaration(&self) -> Option<Symbol> {
        match &self.node {
            Node::Symbol { symbol, .. } => Some(*symbol),
            Node::Member(member) => member.inner.declaration(),
            _ => None,
        }
    }
}
