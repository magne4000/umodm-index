//! What a text declares, and where: the classes of a script with their functions and
//! variables, the elements of an XML file that have a name. It says what a change is
//! of, and what may be there once.
//!
//! WitcherScript nests a function in a class at most, so its braces are all it takes
//! to tell its parts:
//! <https://cdprojektred.atlassian.net/wiki/spaces/W3REDkit/pages/36307090/WS+Language+Guide>

use super::lines::{Is, Kind, Line};

/// What a declaration is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// One that holds others: a class, a state, an element.
    Holder,
    /// A function or an event, with its body.
    Function,
    /// Variables of a class.
    Variables,
    /// Variables of a function, which come before all it does.
    Locals,
    /// Anything else that has a name of its own.
    Other,
}

/// A declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decl {
    pub what: What,
    /// The names it declares, each as people read it: `CR4Player.OnSpawned`.
    pub names: Vec<String>,
    /// What tells it from another of its name: a variable's type; empty for one whose
    /// lines do.
    pub is: String,
    /// The lines it takes, from the first to past the last.
    pub from: usize,
    pub to: usize,
    /// The one it is in.
    pub within: Option<usize>,
}

/// What a text declares, in its order.
#[derive(Clone, Debug, Default)]
pub struct Outline {
    pub decls: Vec<Decl>,
    /// By line, the innermost declaration that starts before it and has it.
    inner: Vec<Option<u32>>,
    /// How deep the text is once it ends: 0 for one whose parts all close.
    pub open: i32,
}

impl Outline {
    pub fn of(lines: &[Line<'_>], kind: Kind) -> Self {
        let mut outline = match kind {
            Kind::Script => script(lines),
            Kind::Markup | Kind::Menu => markup(lines),
            Kind::Plain => Self::default(),
        };
        outline.inner = vec![None; lines.len() + 1];
        // One inside another comes after it.
        for (at, decl) in outline.decls.iter().enumerate() {
            let inside = decl.from + 1..decl.to.max(decl.from + 1);
            for line in inside {
                if let Some(inner) = outline.inner.get_mut(line) {
                    *inner = Some(at as u32);
                }
            }
        }
        outline
    }

    /// The innermost declaration that what is added before `line` is in.
    pub fn around(&self, line: usize) -> Option<&Decl> {
        let at = (*self.inner.get(line)?)?;
        self.decls.get(at as usize)
    }

    /// The name of the innermost declaration `line` is of.
    pub fn name(&self, line: usize) -> &str {
        let own = self
            .decls
            .iter()
            .rev()
            .find(|decl| decl.from <= line && line < decl.to && decl.what != What::Locals);
        own.and_then(|decl| decl.names.first())
            .map_or("", String::as_str)
    }
}

/// How a line opens and closes parts: how far below its start it goes, and where it
/// ends.
pub fn balance(line: &Line<'_>, kind: Kind) -> (i32, i32) {
    let (mut least, mut depth) = (0, 0);
    let mut step = |by: i32| {
        depth += by;
        least = least.min(depth);
    };
    match kind {
        Kind::Script => {
            for token in line.code() {
                match token {
                    "{" => step(1),
                    "}" => step(-1),
                    _ => {}
                }
            }
        }
        Kind::Markup | Kind::Menu => {
            let tokens: Vec<&str> = line.code().collect();
            for (at, token) in tokens.iter().enumerate() {
                let next = tokens.get(at + 1).copied().unwrap_or_default();
                match *token {
                    "<" if next == "/" => step(-1),
                    "<" if next != "?" && next != "!" => step(1),
                    "/" if next == ">" => step(-1),
                    _ => {}
                }
            }
        }
        Kind::Plain => {}
    }
    (least, depth)
}

/// A token of the code, with its line.
type Piece<'t> = (&'t str, Is, usize);

fn pieces<'t>(lines: &[Line<'t>]) -> Vec<Piece<'t>> {
    let all = lines.iter().enumerate().flat_map(|(line, own)| {
        let tokens = own.tokens.iter().enumerate();
        tokens.map(move |(at, token)| (own.token(at), token.is, line))
    });
    all.collect()
}

fn script(lines: &[Line<'_>]) -> Outline {
    let pieces = pieces(lines);
    let mut outline = Outline::default();
    // The holders the code is in now.
    let mut open: Vec<usize> = Vec::new();
    let mut at = 0;
    // Where the statement read now starts.
    let mut start = 0;
    while let Some(&(token, _, line)) = pieces.get(at) {
        match token {
            "}" => {
                match open.pop() {
                    Some(holder) => outline.decls[holder].to = line + 1,
                    None => outline.open -= 1,
                }
                at += 1;
                start = at;
            }
            ";" => {
                at += 1;
                outline.declare(&pieces[start..at], None, &open);
                start = at;
            }
            "{" => {
                let said = &pieces[start..at];
                let holds = |word: &&str| said.iter().any(|(token, ..)| token == word);
                let holder = ["class", "struct", "state"].iter().any(holds)
                    && !["function", "event"].iter().any(holds);
                if holder {
                    if let Some(own) = outline.declare(said, None, &open) {
                        open.push(own);
                    }
                    at += 1;
                } else {
                    let end = closing(&pieces, at);
                    if end.is_none() {
                        outline.open += 1;
                    }
                    let end = end.unwrap_or(pieces.len());
                    outline.declare(said, Some(&pieces[at..end]), &open);
                    at = end;
                }
                start = at;
            }
            "(" => at = past(&pieces, at),
            _ => at += 1,
        }
    }
    outline.open += open.len() as i32;
    for holder in open {
        outline.decls[holder].to = lines.len();
    }
    outline
}

/// Past the brace that closes the one at `at`; none where none does.
fn closing(pieces: &[Piece<'_>], at: usize) -> Option<usize> {
    let mut depth = 0;
    for (own, (token, ..)) in pieces.iter().enumerate().skip(at) {
        match *token {
            "{" => depth += 1,
            "}" => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(own + 1);
        }
    }
    None
}

/// Past the parenthesis that closes the one at `at`; right past that one when none
/// does before the statement ends.
fn past(pieces: &[Piece<'_>], at: usize) -> usize {
    let mut depth = 0;
    for (own, (token, ..)) in pieces.iter().enumerate().skip(at) {
        match *token {
            "(" => depth += 1,
            ")" => depth -= 1,
            "{" | "}" | ";" => break,
            _ => {}
        }
        if depth == 0 {
            return own + 1;
        }
    }
    at + 1
}

impl Outline {
    /// Adds what the statement `said` declares, in the last of `open`; `body` is a
    /// function's. Returns its place.
    fn declare(
        &mut self,
        said: &[Piece<'_>],
        body: Option<&[Piece<'_>]>,
        open: &[usize],
    ) -> Option<usize> {
        let (_, _, from) = *said.first()?;
        let last = body.and_then(<[_]>::last).or(said.last())?.2;
        let word = |at: usize| said.get(at).map_or("", |(token, ..)| *token);
        let find = |name: &str| said.iter().position(|(token, ..)| *token == name);
        let within = open.last().copied();
        let holder = within.map(|at| self.decls[at].names[0].clone());
        // `@addMethod( CR4Player )` says which class a function is of.
        let noted = (word(0) == "@").then(|| (word(1), word(3)));
        let of = |name: &str| match (noted, &holder) {
            (Some(("addMethod" | "addField", class)), _) => format!("{class}.{name}"),
            (Some((note, class)), _) => format!("@{note} {class}.{name}"),
            (None, Some(holder)) => format!("{holder}.{name}"),
            (None, None) => name.to_owned(),
        };
        let (what, names, is) = if let Some(at) = find("function").or(find("event")) {
            (What::Function, vec![of(word(at + 1))], String::new())
        } else if let Some(at) = ["class", "struct", "state"]
            .iter()
            .find_map(|name| find(name))
        {
            let name = match (word(at), word(at + 2)) {
                ("state", "in") => format!("{} in {}", word(at + 1), word(at + 3)),
                _ => word(at + 1).to_owned(),
            };
            (What::Holder, vec![name], String::new())
        } else if let Some(at) = find("var") {
            let (names, is) = variables(&said[at + 1..]);
            let names = names.into_iter().map(of).collect();
            (What::Variables, names, is)
        } else if let Some(at) = ["enum", "autobind"].iter().find_map(|name| find(name)) {
            (What::Other, vec![of(word(at + 1))], String::new())
        } else if let word @ ("default" | "hint") = word(0) {
            let name = said.get(1).map_or("", |(token, ..)| *token);
            (
                What::Other,
                vec![format!("{word} {}", of(name))],
                String::new(),
            )
        } else if word(0) == "defaults" {
            (What::Other, vec![of("defaults")], String::new())
        } else {
            return None;
        };
        if names.iter().all(String::is_empty) || names.is_empty() {
            return None;
        }
        let own = self.decls.len();
        self.decls.push(Decl {
            what,
            names,
            is,
            from,
            to: last + 1,
            within,
        });
        if what == What::Function {
            self.locals(own, body.unwrap_or_default());
        }
        Some(own)
    }

    /// Adds the variables of the function `own`, whose code is `body`.
    fn locals(&mut self, own: usize, body: &[Piece<'_>]) {
        let mut start = 1;
        for (at, (token, ..)) in body.iter().enumerate() {
            if !matches!(*token, ";" | "{" | "}") {
                continue;
            }
            let said = &body[start.min(at)..=at];
            if said[0].0 == "var" {
                let function = self.decls[own].names[0].clone();
                let (names, is) = variables(&said[1..]);
                self.decls.push(Decl {
                    what: What::Locals,
                    names: names
                        .iter()
                        .map(|name| format!("{function}:{name}"))
                        .collect(),
                    is,
                    from: said[0].2,
                    to: said[said.len() - 1].2 + 1,
                    within: Some(own),
                });
            }
            start = at + 1;
        }
    }
}

/// The names `said` declares, what follows `var`, and their type.
fn variables<'t>(said: &[Piece<'t>]) -> (Vec<&'t str>, String) {
    let colon = said.iter().position(|(token, ..)| *token == ":");
    let (names, is) = said.split_at(colon.unwrap_or(said.len()));
    let names = names.iter().filter(|(_, is, _)| *is == Is::Word);
    let is = is.iter().map(|(token, ..)| *token);
    let is: String = is.filter(|token| !matches!(*token, ":" | ";")).collect();
    (names.map(|(token, ..)| *token).collect(), is)
}

/// The attributes that name an element of the game's XML files.
const NAMED_BY: [&str; 4] = ["name", "name_name", "id", "item_name"];

fn markup(lines: &[Line<'_>]) -> Outline {
    let pieces = pieces(lines);
    let mut outline = Outline::default();
    // The elements the text is in now, each with its declaration, if it has a name.
    let mut open: Vec<Option<usize>> = Vec::new();
    let mut at = 0;
    while let Some(&(token, _, from)) = pieces.get(at) {
        let next = pieces.get(at + 1).map_or("", |(token, ..)| *token);
        if token != "<" || matches!(next, "?" | "!") {
            at += 1;
            continue;
        }
        let end = pieces[at..].iter().position(|(token, ..)| *token == ">");
        let end = at + end.unwrap_or(pieces.len() - at);
        let last = pieces.get(end).map_or(from, |(.., line)| *line);
        let tag = &pieces[at + 1..end];
        at = end + 1;
        if next == "/" {
            match open.pop() {
                Some(Some(own)) => outline.decls[own].to = last + 1,
                Some(None) => {}
                None => outline.open -= 1,
            }
            continue;
        }
        let named = tag.windows(3).find_map(|window| match window {
            [(name, ..), ("=", ..), (value, Is::Text, _)] if NAMED_BY.contains(name) => {
                Some(value.trim_matches('"'))
            }
            _ => None,
        });
        let within = open.iter().rev().find_map(|own| *own);
        let own = named.filter(|name| !name.is_empty()).map(|name| {
            let name = match within {
                Some(at) => format!("{}/{name}", outline.decls[at].names[0]),
                None => name.to_owned(),
            };
            outline.decls.push(Decl {
                what: What::Holder,
                names: vec![name],
                is: String::new(),
                from,
                to: last + 1,
                within,
            });
            outline.decls.len() - 1
        });
        if tag.last().is_none_or(|(token, ..)| *token != "/") {
            open.push(own);
        }
    }
    outline.open += open.len() as i32;
    for own in open.into_iter().flatten() {
        outline.decls[own].to = lines.len();
    }
    outline
}

#[cfg(test)]
mod tests {
    use super::{Outline, What};
    use crate::merge::lines::{Kind, lines};

    fn told(text: &str, kind: Kind) -> Vec<String> {
        let outline = Outline::of(&lines(text, kind), kind);
        assert_eq!(outline.open, 0, "{text}");
        let told = outline.decls.iter().map(|decl| {
            let is = match decl.is.as_str() {
                "" => String::new(),
                is => format!(" : {is}"),
            };
            format!("{}..{} {}{is}", decl.from, decl.to, decl.names.join(", "))
        });
        told.collect()
    }

    const SCRIPT: &str = "\
import class CObject {}
/* a { class } */
statemachine abstract class CR4Player extends CPlayer
{
	protected editable saved var a, b : float;	default a = 1.0;
	private var list : array< SItem >;
	hint a = \"{ no }\";
	autobind head : CHead = any;
	defaults { b = 2; }

	event OnSpawned( data : SData )
	{
		var i, j : int;
		var s : string;

		if( i ) { s = \"}\"; }
	}
	import final function GetIt() : bool;
	private latent function Walk( to : Vector,
		optional fast : bool ) : bool
	{
		return true;
	}
}
state Combat in CR4Player extends Base { event OnEnter() { } }
enum EKind { K_One, K_Two = 3 }
exec function cheat() { }
@addMethod(CR4Player)
function Fly() { var up : float; }
@wrapMethod(CR4Player) function Walk( to : Vector ) : bool { return wrappedMethod( to ); }
@addField(CR4Player)
var wings : int;";

    #[test]
    fn a_script_is_its_classes_and_their_members() {
        assert_eq!(
            told(SCRIPT, Kind::Script),
            [
                "0..1 CObject",
                "2..24 CR4Player",
                "4..5 CR4Player.a, CR4Player.b : float",
                "4..5 default CR4Player.a",
                "5..6 CR4Player.list : array<SItem>",
                "6..7 hint CR4Player.a",
                "7..8 CR4Player.head",
                "8..9 CR4Player.defaults",
                "10..17 CR4Player.OnSpawned",
                "12..13 CR4Player.OnSpawned:i, CR4Player.OnSpawned:j : int",
                "13..14 CR4Player.OnSpawned:s : string",
                "17..18 CR4Player.GetIt",
                "18..23 CR4Player.Walk",
                "24..25 Combat in CR4Player",
                "24..25 Combat in CR4Player.OnEnter",
                "25..26 EKind",
                "26..27 cheat",
                "27..29 CR4Player.Fly",
                "28..29 CR4Player.Fly:up : float",
                "29..30 @wrapMethod CR4Player.Walk",
                "30..32 CR4Player.wings : int",
            ]
        );
    }

    #[test]
    fn a_line_is_of_what_is_around_it() {
        let lines = lines(SCRIPT, Kind::Script);
        let outline = Outline::of(&lines, Kind::Script);
        let around = |line| {
            outline
                .around(line)
                .map(|decl| (decl.what, decl.names[0].as_str()))
        };
        assert_eq!(around(2), None);
        assert_eq!(around(9), Some((What::Holder, "CR4Player")));
        assert_eq!(around(10), Some((What::Holder, "CR4Player")));
        assert_eq!(around(14), Some((What::Function, "CR4Player.OnSpawned")));
        assert_eq!(around(16), Some((What::Function, "CR4Player.OnSpawned")));
        assert_eq!(around(17), Some((What::Holder, "CR4Player")));
        assert_eq!(outline.name(12), "CR4Player.OnSpawned");
        assert_eq!(outline.name(4), "default CR4Player.a");
        assert_eq!(outline.name(9), "CR4Player");
        assert_eq!(outline.name(1), "");
    }

    #[test]
    fn parts_left_open_are_told() {
        for (text, open) in [
            ("class A {\nfunction f() {\n}\n", 1),
            ("class A {}\n}", -1),
            ("function f() {\nif( a ) {\n}\n", 1),
        ] {
            let lines = lines(text, Kind::Script);
            assert_eq!(Outline::of(&lines, Kind::Script).open, open, "{text}");
        }
    }

    #[test]
    fn a_markup_is_its_named_elements() {
        let text = "\
<?xml version=\"1.0\"?>
<redxml>
	<items>
		<!-- <item name=\"No\"> -->
		<item name=\"Sword\" price=\"1\">
			<tags>a</tags>
			<ability name=\"Sharp\"/>
		</item>
		<item name=\"Axe\"/>
	</items>
</redxml>";
        assert_eq!(
            told(text, Kind::Markup),
            ["4..8 Sword", "6..7 Sword/Sharp", "8..9 Axe"]
        );
    }
}
