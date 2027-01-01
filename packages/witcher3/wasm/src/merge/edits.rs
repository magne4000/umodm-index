//! What a mod's copy of a file changes of the game's own: each change as small as it
//! can be told by itself.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput, Token as Interned};

use super::lines::{Is, Kind, Line, lines};
use super::outline::{Decl, Outline, What, balance};

/// A text, with what it declares.
pub struct Source<'t> {
    pub kind: Kind,
    pub lines: Vec<Line<'t>>,
    pub outline: Outline,
    /// Where each line starts, counted in tokens: a line has a place for each, and one
    /// for its end. One more, for the end of the text.
    starts: Vec<u32>,
    /// How each line opens and closes parts.
    balance: Vec<(i32, i32)>,
}

impl<'t> Source<'t> {
    pub fn of(text: &'t str, kind: Kind) -> Self {
        let lines = lines(text, kind);
        let mut starts = Vec::with_capacity(lines.len() + 1);
        let mut at = 0;
        for line in &lines {
            starts.push(at);
            at += line.tokens.len() as u32 + 1;
        }
        starts.push(at);
        Self {
            outline: Outline::of(&lines, kind),
            balance: lines.iter().map(|line| balance(line, kind)).collect(),
            kind,
            lines,
            starts,
        }
    }

    /// Whether the parts that open in the lines `at` close there too, and none does
    /// that opens before them.
    fn is_whole(&self, at: Range<usize>) -> bool {
        let mut depth = 0;
        for (least, net) in &self.balance[at] {
            if depth + least < 0 {
                return false;
            }
            depth += net;
        }
        depth == 0
    }

    /// The functions it has, by name.
    fn functions(&self) -> impl Iterator<Item = (&str, usize)> {
        let decls = self.outline.decls.iter().enumerate();
        decls
            .filter(|(_, decl)| decl.what == What::Function)
            .map(|(at, decl)| (decl.names[0].as_str(), at))
    }
}

/// The part of a text that is compared line by line: what does something, but for the
/// variables of the functions both texts have, which have no order that counts.
struct Compared<'s, 't> {
    of: &'s Source<'t>,
    lines: Vec<usize>,
    /// Whether a line declares such variables.
    is_local: Vec<bool>,
}

impl<'s, 't> Compared<'s, 't> {
    fn of(of: &'s Source<'t>, shared: &HashSet<&str>) -> Self {
        let mut is_local = vec![false; of.lines.len()];
        for decl in locals(of, shared) {
            is_local[decl.from..decl.to].fill(true);
        }
        let lines = 0..of.lines.len();
        Self {
            lines: lines
                .filter(|&at| !of.lines[at].is_idle() && !is_local[at])
                .collect(),
            is_local,
            of,
        }
    }

    /// What two lines have the same: what they do, and what they are in. The lines of
    /// one function are never those of another, however alike, where `is_told` which is
    /// of which.
    fn keys(&self, is_told: bool) -> impl Iterator<Item = (&'s str, String)> {
        self.lines.iter().map(move |&at| {
            let within = self.of.outline.around(at).filter(|_| is_told);
            let within = within.map_or("", |decl| decl.names[0].as_str());
            (within, self.of.lines[at].key())
        })
    }

    /// The lines of the text from the first of `at`, ones compared, to the last.
    fn lines_of(&self, at: &Range<usize>) -> Range<usize> {
        match at.is_empty() {
            true => self.next(at.start)..self.next(at.start),
            false => self.lines[at.start]..self.lines[at.end - 1] + 1,
        }
    }

    /// The line of the one compared `at`, or the end of the text.
    fn next(&self, at: usize) -> usize {
        self.lines.get(at).copied().unwrap_or(self.of.lines.len())
    }

    /// The line past the one compared before `at` and the variables after it.
    fn last(&self, at: usize) -> usize {
        let last = at.checked_sub(1).map_or(0, |at| self.lines[at] + 1);
        let mut between = (last..self.next(at)).rev();
        between
            .find(|&line| self.is_local[line])
            .map_or(last, |line| line + 1)
    }

    /// The lines of `at` that declare variables, from the first to the last.
    fn locals_in(&self, at: &Range<usize>) -> Option<Range<usize>> {
        let mut own = at.clone().filter(|&line| self.is_local[line]);
        let first = own.next()?;
        Some(first..own.next_back().unwrap_or(first) + 1)
    }

    fn is_whole(&self, at: Range<usize>) -> bool {
        self.of.is_whole(self.lines_of(&at))
    }
}

/// The variables of the functions `shared` that `of` declares on lines of their own.
fn locals<'s>(of: &'s Source<'_>, shared: &HashSet<&str>) -> Vec<&'s Decl> {
    let decls = &of.outline.decls;
    let mut found: Vec<&Decl> = Vec::new();
    let is_shared = |decl: &&Decl| {
        let function = decl.within.map(|at| &decls[at]);
        decl.what == What::Locals
            && function.is_some_and(|it| shared.contains(it.names[0].as_str()))
    };
    let all: Vec<&Decl> = decls.iter().filter(is_shared).collect();
    for own in all.chunk_by(|one, next| next.from < one.to) {
        let (from, to) = (own[0].from, own[own.len() - 1].to);
        let mut code = of.lines[from..to].iter().flat_map(Line::code);
        let ends = code.clone().filter(|&token| token == ";").count();
        if code.next() == Some("var") && code.last() == Some(";") && ends == own.len() {
            found.extend(own);
        }
    }
    found
}

/// Lines that differ.
struct Hunk {
    /// Those of the game's; for lines that are only added, those they come before.
    was: Range<usize>,
    /// Those of the mod's, blank ones and comments around them included where they are
    /// not the game's.
    now: Range<usize>,
    /// The line of the game's before which added lines are put, some blank ones or
    /// comments before the one they come before.
    at: usize,
}

/// What a change puts in the place of the game's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum New<'t> {
    /// Whole lines, in the place of the game's lines.
    Lines {
        at: Range<usize>,
        lines: Vec<Cow<'t, str>>,
    },
    /// Variables of a function, all of the type `is`, declared before the game's line
    /// `at`.
    Variables {
        at: usize,
        names: Vec<String>,
        is: String,
    },
    /// A piece of the game's line `line`, in the place of its bytes `at`.
    Piece {
        line: usize,
        at: Range<usize>,
        text: &'t str,
    },
}

/// One change of a mod's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit<'t> {
    pub new: New<'t>,
    /// What it changes, for people.
    pub name: String,
    /// Where, in the tokens of the game's text; the same twice for one that only adds.
    pub from: u32,
    pub to: u32,
    /// Tells what it makes of the place from anything else.
    pub makes: u64,
    /// What it declares that the game's text does not, each with what it is.
    pub adds: Vec<(String, String)>,
    /// The names of `adds` as the code has them, which other changes may use.
    pub short: Vec<String>,
    /// The names the code it puts there has.
    pub words: HashSet<&'t str>,
    /// Those of one number open and close parts together.
    pub group: Option<u32>,
}

/// How a function declares variables.
pub fn declared(names: &[&str], is: &str) -> String {
    format!("\t\tvar {} : {is};", names.join(", "))
}

/// The changes `mod_` makes to `base`, in the order of their places. What a copy of an
/// older game's file lacks is no change: the game has it since.
pub fn edits<'t>(base: &Source<'_>, mod_: &Source<'t>) -> Vec<Edit<'t>> {
    let own: HashSet<&str> = names(&base.outline).collect();
    let shared = shared(base, mod_);
    let missing = missing(base, mod_).map(|decl| (decl.from, decl.to));
    let missing: BTreeMap<usize, usize> = missing.collect();
    let mut found = Vec::new();
    let hunks = hunks(base, mod_, &shared).into_iter();
    for hunk in hunks.flat_map(|hunk| apart(base, &missing, hunk)) {
        if hunk.was.is_empty() {
            added(base, mod_, &hunk, &own, &mut found);
        } else {
            changed(base, mod_, hunk.was, hunk.now, &own, &mut found);
        }
    }
    variables(base, mod_, &shared, &mut found);
    found.sort_by_key(|edit| (edit.from, edit.to));
    group(base, mod_, &mut found);
    if base.kind == Kind::Menu || is_older(base, mod_) {
        let takes_out =
            |edit: &Edit<'_>| matches!(&edit.new, New::Lines { lines, .. } if lines.is_empty());
        // One it has elsewhere, it moves.
        let there: HashSet<&str> = names(&mod_.outline).collect();
        let moves = |edit: &Edit<'_>| {
            let New::Lines { at, .. } = &edit.new else {
                return false;
            };
            let mut decls = base
                .outline
                .decls
                .iter()
                .filter(|decl| at.contains(&decl.from));
            decls.any(|decl| decl.names.iter().any(|name| there.contains(name.as_str())))
        };
        let takes_out = |edit: &Edit<'_>| takes_out(edit) && !moves(edit);
        // Those that go with one that puts something there are the mod's.
        let puts = found.iter().filter(|edit| !takes_out(edit));
        let puts: HashSet<u32> = puts.filter_map(|edit| edit.group).collect();
        found.retain(|edit| {
            !takes_out(edit) || edit.group.is_some_and(|group| puts.contains(&group))
        });
    }
    found
}

/// Whether what `mod_` declares can be told from its text as it can from `base`: one
/// that has a brace too many says nothing sure of what comes after it.
fn is_told(base: &Source<'_>, mod_: &Source<'_>) -> bool {
    mod_.outline.open == base.outline.open
}

/// `hunk` with each whole declaration the mod does without, by its lines in `missing`,
/// by itself: what the mod has there is no other of it.
fn apart(base: &Source<'_>, missing: &BTreeMap<usize, usize>, mut hunk: Hunk) -> Vec<Hunk> {
    let mut hunks = Vec::new();
    if !hunk.now.is_empty() && !hunk.was.is_empty() {
        let mut gone = |was: Range<usize>| {
            hunks.push(Hunk {
                at: was.start,
                was,
                now: hunk.now.start..hunk.now.start,
            });
        };
        let solid = |line: &usize| !base.lines[*line].is_idle();
        while let Some(first) = hunk.was.clone().find(solid)
            && let Some(&to) = missing.get(&first)
            && to <= hunk.was.end
        {
            gone(first..to);
            hunk.was.start = to;
        }
        while let Some(last) = hunk.was.clone().rev().find(solid)
            && let Some((&from, _)) = missing.range(hunk.was.clone()).find(|it| *it.1 == last + 1)
        {
            gone(from..last + 1);
            hunk.was.end = from;
        }
        if hunk.was.clone().all(|line| !solid(&line)) {
            hunk.was.end = hunk.was.start;
            hunk.at = hunk.was.start;
        }
    }
    hunks.push(hunk);
    hunks
}

/// The names of the functions both have.
fn shared<'s>(base: &'s Source<'_>, mod_: &Source<'_>) -> HashSet<&'s str> {
    let there: HashSet<&str> = mod_.functions().map(|(name, _)| name).collect();
    let own = base.functions().map(|(name, _)| name);
    let is_told = is_told(base, mod_);
    own.filter(|name| is_told && there.contains(name)).collect()
}

fn names(outline: &Outline) -> impl Iterator<Item = &str> {
    outline
        .decls
        .iter()
        .flat_map(|decl| &decl.names)
        .map(String::as_str)
}

/// The lines that differ. Of the places a run of lines may be said to be added at, or
/// taken from, the one where its parts open and close within it, else the last.
fn hunks(base: &Source<'_>, mod_: &Source<'_>, shared: &HashSet<&str>) -> Vec<Hunk> {
    let is_told = is_told(base, mod_);
    let (base, mod_) = (Compared::of(base, shared), Compared::of(mod_, shared));
    let mut input = InternedInput::default();
    input.update_before(base.keys(is_told));
    input.update_after(mod_.keys(is_told));
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_no_heuristic(&input);
    let (before, after) = (&input.before[..], &input.after[..]);
    let whole = |range: &Range<u32>| range.start as usize..range.end as usize;
    let all = diff
        .hunks()
        .map(|hunk| (whole(&hunk.before), whole(&hunk.after)));
    let all: Vec<(Range<usize>, Range<usize>)> = all.collect();
    let mut hunks = Vec::with_capacity(all.len());
    for (at, (was, now)) in all.iter().enumerate() {
        // No further than the changes before and after it.
        let (start, start_now) = match at.checked_sub(1).map(|at| &all[at]) {
            Some((was, now)) => (was.end, now.end),
            None => (0, 0),
        };
        let (end, end_now) = match all.get(at + 1) {
            Some((was, now)) => (was.start, now.start),
            None => (before.len(), after.len()),
        };
        let by = if was.is_empty() {
            slide(&after[..end_now], start_now, now, |at| mod_.is_whole(at))
        } else if now.is_empty() {
            slide(&before[..end], start, was, |at| base.is_whole(at))
        } else {
            0
        };
        let (was, now) = (moved(was, by), moved(now, by));
        let mut hunk = Hunk {
            was: base.lines_of(&was),
            now: mod_.lines_of(&now),
            at: base.next(was.start),
        };
        if was.is_empty() {
            let before = base.last(was.start);
            let (first, last) = (mod_.last(now.start), mod_.next(now.end));
            // What does nothing around what is added may be the game's.
            let own = &base.of.lines[before..hunk.at];
            let is_own = |line: &Line<'_>| {
                own.iter().any(|own| match line.is_blank() {
                    true => own.is_blank(),
                    false => own.text.trim() == line.text.trim(),
                })
            };
            let mut above = mod_.of.lines[first..hunk.now.start].iter();
            let above = above.position(|line| !is_own(line));
            hunk.now.start = above.map_or(hunk.now.start, |at| first + at);
            if hunk.now.start == first {
                hunk.at = before;
            }
            // The game's own comes after it there, and before it elsewhere.
            let is_mods = |line: &Line<'_>| !is_own(line) || hunk.at != before && line.is_blank();
            let mut below = mod_.of.lines[hunk.now.end..last].iter();
            let below = below.rposition(is_mods);
            hunk.now.end += below.map_or(0, |at| at + 1);
        } else if let (Some(was), Some(now)) =
            (base.locals_in(&hunk.was), mod_.locals_in(&hunk.now))
        {
            // The variables between what is before them and after are told apart.
            hunks.push(Hunk {
                was: hunk.was.start..was.start,
                now: hunk.now.start..now.start,
                at: hunk.at,
            });
            hunk.was.start = was.end;
            hunk.now.start = now.end;
            hunk.at = was.end;
        }
        hunks.push(hunk);
    }
    hunks
}

fn moved(range: &Range<usize>, by: isize) -> Range<usize> {
    let to = |at: usize| at.checked_add_signed(by).expect("inside the text");
    to(range.start)..to(range.end)
}

/// How far the run `at` of `lines` moves, from `start` on, as the line before it is
/// its last one, or the one after it its first.
fn slide(
    lines: &[Interned],
    start: usize,
    at: &Range<usize>,
    is_whole: impl Fn(Range<usize>) -> bool,
) -> isize {
    let up = { start..at.start }
        .rev()
        .take_while(|&line| lines[line] == lines[line + at.len()]);
    let down = (at.end..lines.len()).take_while(|&line| lines[line] == lines[line - at.len()]);
    let (up, down) = (up.count() as isize, down.count() as isize);
    let mut places = (-up..=down).rev();
    places.find(|&by| is_whole(moved(at, by))).unwrap_or(0)
}

/// Adds to `found` what the lines of `hunk` that `mod_` adds are: each declaration by
/// itself, where they are whole ones.
fn added<'t>(
    base: &Source<'_>,
    mod_: &Source<'t>,
    hunk: &Hunk,
    own: &HashSet<&str>,
    found: &mut Vec<Edit<'t>>,
) {
    let (next, now) = (hunk.was.start, &hunk.now);
    let add = |now: Range<usize>| {
        let mut edit = whole(base, mod_, next..next, now, own);
        if let New::Lines { at, .. } = &mut edit.new {
            *at = hunk.at..hunk.at;
        }
        edit
    };
    let idle = |lines: Range<usize>| mod_.lines[lines].iter().all(Line::is_idle);
    let mut from = now.start;
    // The last one, which the blank lines at the end go with.
    let mut last: Option<(usize, Range<usize>)> = None;
    let decls = mod_.outline.decls.iter();
    for decl in decls.filter(|decl| now.start <= decl.from && decl.to <= now.end) {
        // One inside what went before it.
        if decl.from < from {
            continue;
        }
        // Only what is whole can go anywhere by itself.
        if decl.what == What::Locals || !idle(from..decl.from) {
            break;
        }
        let mut edit = add(from..decl.to);
        edit.name = decl.names.join(", ");
        last = Some((found.len(), from..decl.to));
        found.push(edit);
        from = decl.to;
    }
    if !idle(from..now.end) {
        found.push(add(from..now.end));
    } else if let Some((at, lines)) = last
        && let New::Lines { lines: own, .. } = &mut found[at].new
    {
        *own = texts(mod_, lines.start..now.end);
    }
}

/// Adds to `found` the variables that the functions `shared` have otherwise in `mod_`:
/// those `base` has none of, and those of another type. One the mod does without stays,
/// as what another mod does may need it.
fn variables(
    base: &Source<'_>,
    mod_: &Source<'_>,
    shared: &HashSet<&str>,
    found: &mut Vec<Edit<'_>>,
) {
    let functions: HashMap<&str, usize> = base.functions().collect();
    let own = locals(base, shared);
    let types: HashMap<&str, &str> = { own.iter() }
        .flat_map(|decl| {
            decl.names
                .iter()
                .map(|name| (name.as_str(), decl.is.as_str()))
        })
        .collect();
    // What is added with its function's other lines is there already.
    let there = found
        .iter()
        .flat_map(|edit| edit.adds.iter().map(|(name, _)| name.clone()));
    let mut there: HashSet<String> = there.collect();
    let mut other: HashMap<&str, &str> = HashMap::new();
    for decl in locals(mod_, shared) {
        let is_new =
            |name: &&String| !types.contains_key(name.as_str()) && there.insert((*name).clone());
        let new: Vec<&String> = decl.names.iter().filter(is_new).collect();
        let changed = decl.names.iter().filter_map(|name| {
            let (name, was) = types.get_key_value(name.as_str())?;
            (*was != decl.is).then_some((*name, decl.is.as_str()))
        });
        other.extend(changed);
        let function = decl
            .within
            .map(|at| mod_.outline.decls[at].names[0].as_str());
        let function = function.and_then(|name| functions.get(name)).copied();
        let place = function.and_then(|at| first_code(base, at));
        let (Some(function), Some(at), false) = (function, place, new.is_empty()) else {
            continue;
        };
        let names: Vec<String> = new.iter().map(|name| short(name).to_owned()).collect();
        found.push(Edit {
            name: base.outline.decls[function].names[0].clone(),
            from: base.starts[at],
            to: base.starts[at],
            makes: hash(
                { names.iter() }
                    .map(String::as_str)
                    .chain([decl.is.as_str()]),
            ),
            adds: { new.iter() }
                .map(|name| ((*name).clone(), decl.is.clone()))
                .collect(),
            short: names.clone(),
            words: HashSet::new(),
            group: None,
            new: New::Variables {
                at,
                names,
                is: decl.is.clone(),
            },
        });
    }
    // One of another type is the game's declaration put otherwise.
    let mut lines: BTreeMap<(usize, usize), Vec<&Decl>> = BTreeMap::new();
    for own in own.chunk_by(|one, next| next.from < one.to) {
        if own
            .iter()
            .flat_map(|decl| &decl.names)
            .any(|name| other.contains_key(name.as_str()))
        {
            lines.insert((own[0].from, own[own.len() - 1].to), own.to_vec());
        }
    }
    for ((from, to), decls) in lines {
        let all = decls.iter().flat_map(|decl| {
            decl.names.iter().map(|name| {
                let is = other.get(name.as_str()).copied().unwrap_or(&decl.is);
                declared(&[short(name)], is)
            })
        });
        let all: Vec<String> = all.collect();
        found.push(Edit {
            name: base.outline.name(from).to_owned(),
            from: base.starts[from],
            to: base.starts[to],
            makes: hash(all.iter().map(String::as_str)),
            adds: Vec::new(),
            short: Vec::new(),
            words: HashSet::new(),
            group: None,
            new: New::Lines {
                at: from..to,
                lines: all.into_iter().map(Cow::Owned).collect(),
            },
        });
    }
}

/// The line that comes after all the variables of the function `at` of `base`.
fn first_code(base: &Source<'_>, at: usize) -> Option<usize> {
    let decl = &base.outline.decls[at];
    let decls = base.outline.decls[at..]
        .iter()
        .take_while(|own| own.from < decl.to);
    let locals = decls.filter(|own| own.what == What::Locals && own.within == Some(at));
    locals.map(|own| own.to).max().or_else(|| {
        let mut lines = decl.from..decl.to;
        let opens = lines.find(|&line| base.lines[line].code().any(|token| token == "{"));
        opens.map(|line| line + 1)
    })
}

fn texts<'t>(mod_: &Source<'t>, lines: Range<usize>) -> Vec<Cow<'t, str>> {
    let lines = mod_.lines[lines].iter();
    lines.map(|line| Cow::Borrowed(line.text)).collect()
}

/// The name of `name` in the code: the last part of `CR4Player.OnSpawned:data`.
fn short(name: &str) -> &str {
    name.rsplit(['.', ':', '/']).next().unwrap_or(name)
}

/// The change that has the lines `now` of `mod_` in the place of `was` of `base`.
fn whole<'t>(
    base: &Source<'_>,
    mod_: &Source<'t>,
    was: Range<usize>,
    now: Range<usize>,
    own: &HashSet<&str>,
) -> Edit<'t> {
    let lines = &mod_.lines[now.clone()];
    let mut adds = Vec::new();
    let mut names = Vec::new();
    for decl in &mod_.outline.decls {
        if !now.contains(&decl.from) {
            continue;
        }
        for name in decl
            .names
            .iter()
            .filter(|name| !own.contains(name.as_str()))
        {
            let is = match decl.is.as_str() {
                "" => {
                    let own = &mod_.lines[decl.from..decl.to.min(now.end)];
                    format!("{:x}", hash(own.iter().flat_map(Line::code)))
                }
                is => is.to_owned(),
            };
            names.push(short(name).to_owned());
            adds.push((name.clone(), is));
        }
    }
    let name = match was.is_empty() {
        true => base
            .outline
            .around(was.start)
            .map_or("", |own| &own.names[0]),
        false => base.outline.name(was.start),
    };
    Edit {
        name: name.to_owned(),
        from: base.starts[was.start],
        to: base.starts[was.end],
        makes: hash(lines.iter().flat_map(Line::code)),
        adds,
        short: names,
        words: { lines.iter() }
            .flat_map(|line| {
                let words = (0..line.tokens.len()).filter(|&at| line.tokens[at].is == Is::Word);
                words.map(|at| line.token(at))
            })
            .collect(),
        group: None,
        new: New::Lines {
            at: was,
            lines: texts(mod_, now),
        },
    }
}

/// Adds to `found` the change of the lines `was` of `base` to `now` of `mod_`: of each
/// line by itself, a piece of it, where there are as many and they are much alike.
fn changed<'t>(
    base: &Source<'_>,
    mod_: &Source<'t>,
    was: Range<usize>,
    now: Range<usize>,
    own: &HashSet<&str>,
    found: &mut Vec<Edit<'t>>,
) {
    let solid = |of: &Source<'_>, at: &Range<usize>| -> Vec<usize> {
        at.clone()
            .filter(|&line| !of.lines[line].is_idle())
            .collect()
    };
    let (olds, news) = (solid(base, &was), solid(mod_, &now));
    if olds.is_empty() && news.is_empty() {
        return;
    }
    if olds.len() == news.len() {
        let pairs = olds.into_iter().zip(news);
        let pieces: Option<Vec<Edit<'t>>> = pairs
            .map(|(was, now)| piece(base, mod_, was, now, own))
            .collect();
        if let Some(pieces) = pieces {
            found.extend(pieces);
            return;
        }
    }
    found.push(whole(base, mod_, was, now, own));
}

/// The change of the line `was` of `base` to `now` of `mod_`, as the one run of tokens
/// that differs; none when most of the line does.
fn piece<'t>(
    base: &Source<'_>,
    mod_: &Source<'t>,
    was: usize,
    now: usize,
    own: &HashSet<&str>,
) -> Option<Edit<'t>> {
    let (a, b) = (&base.lines[was], &mod_.lines[now]);
    let (many, more) = (a.tokens.len(), b.tokens.len());
    let least = many.min(more);
    if a.key() == b.key() {
        return None;
    }
    let front = (0..least)
        .take_while(|&at| a.token(at) == b.token(at))
        .count();
    let back = (0..least - front)
        .take_while(|&at| a.token(many - 1 - at) == b.token(more - 1 - at))
        .count();
    if 2 * (front + back) < many.max(more) || front + back == 0 {
        return None;
    }
    // From the end of what is the same before to the start of what is after.
    let between = |line: &Line<'_>| {
        let count = line.tokens.len();
        let start = match front {
            0 => line.tokens[0].start,
            front => line.tokens[front - 1].end,
        };
        let end = match back {
            0 => line.tokens[count - 1].end,
            back => line.tokens[count - back].start,
        };
        start as usize..end.max(start) as usize
    };
    let new = front..more - back;
    let mut edit = whole(base, mod_, was..was + 1, now..now + 1, own);
    edit.words = new
        .clone()
        .filter(|&at| b.tokens[at].is == Is::Word)
        .map(|at| b.token(at))
        .collect();
    edit.makes = hash(new.map(|at| b.token(at)));
    // It takes the token after it as well: two that change what is side by side
    // change one thing.
    edit.from = base.starts[was] + front as u32;
    edit.to = base.starts[was] + (many - back) as u32 + 1;
    edit.new = New::Piece {
        line: was,
        at: between(a),
        text: &b.text[between(b)],
    };
    Some(edit)
}

/// Has the changes that open a part and close it go together, as an `if` put around
/// what the game does is two, and those that would be read otherwise without what is
/// beside them: an `else`, an `if` that is of the line after it. They are the same as
/// another mod's only where all of them are, and nothing is added right beside one
/// that it would then be inside or outside of otherwise than either mod has it.
fn group(base: &Source<'_>, mod_: &Source<'_>, found: &mut [Edit<'_>]) {
    let mut groups: Vec<Option<u32>> = vec![None; found.len()];
    let mut alone: Vec<bool> = vec![false; found.len()];
    let (mut open, mut next) = (0, 0);
    let mut last = None;
    for (at, edit) in found.iter().enumerate() {
        let (was, now) = match &edit.new {
            New::Lines { at, lines } => {
                let was: Vec<&str> = base.lines[at.clone()].iter().map(|it| it.text).collect();
                (was.join("\n"), lines.join("\n"))
            }
            New::Variables { .. } => continue,
            New::Piece { line, at, text } => (
                base.lines[*line].text[at.clone()].to_owned(),
                text.to_string(),
            ),
        };
        let (was, now) = (Part::of(&was, mod_.kind), Part::of(&now, mod_.kind));
        let is_whole_line = matches!(edit.new, New::Lines { .. });
        // One that starts with an `else` is of the `if` the change before it may put.
        let follows = is_whole_line && now.follows && !was.follows;
        let before = last.filter(|&last: &usize| found[last].name == edit.name);
        if follows
            && let Some(before) = before
            && open == 0
        {
            groups[at] = Some(*groups[before].get_or_insert(next));
            next += 1;
        }
        if (was.least, was.net) != (now.least, now.net) {
            groups[at] = groups[at].or(Some(next));
            open += now.net - was.net;
            if open == 0 {
                next += 1;
            }
        } else if is_whole_line && now.goes_on && !was.goes_on && groups[at].is_none() {
            groups[at] = Some(next);
            next += u32::from(open == 0);
        }
        // A part that opens whole may have more before it, or in it.
        alone[at] = now.goes_on || follows || (was.least, was.net) != (0, 0);
        last = Some(at);
    }
    let mut all: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for (edit, group) in found.iter().zip(&groups) {
        if let Some(group) = group {
            let own = format!("{} {} {:x}", edit.from, edit.to, edit.makes);
            all.entry(*group).or_default().push(own);
        }
    }
    for ((edit, group), alone) in found.iter_mut().zip(groups).zip(alone) {
        let Some(group) = group else { continue };
        edit.group = Some(group);
        edit.makes ^= hash(all[&group].iter().map(String::as_str));
        if alone {
            edit.from = edit.from.saturating_sub(1);
            edit.to += 1;
        }
    }
}

/// How a piece of a text stands among what is around it.
struct Part {
    /// How far below its start it closes what opens before it, and how deep it ends.
    least: i32,
    net: i32,
    /// Whether it is of what comes before it: an `else`.
    follows: bool,
    /// Whether what comes after it is of it: an `if` with no brace.
    goes_on: bool,
}

impl Part {
    fn of(text: &str, kind: Kind) -> Self {
        let own = lines(text, kind);
        let (mut least, mut net) = (0, 0);
        for line in &own {
            let (below, by) = balance(line, kind);
            least = least.min(net + below);
            net += by;
        }
        let mut code = own.iter().flat_map(Line::code);
        let is_script = kind == Kind::Script;
        Self {
            least,
            net,
            follows: is_script && code.clone().next() == Some("else"),
            goes_on: is_script
                && code
                    .next_back()
                    .is_some_and(|it| !matches!(it, ";" | "}" | "{" | ":")),
        }
    }
}

/// FNV-1a, 64 bits, over `tokens`.
pub fn hash<'t>(tokens: impl Iterator<Item = &'t str>) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for token in tokens {
        for byte in token.bytes().chain([1]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// Whether `mod_` is a copy of the file of an older game than `base` is: it has nothing
/// of a function or a variable of a class the game has, not even in a comment. No mod
/// takes one out, as what uses it would not find it.
pub fn is_older(base: &Source<'_>, mod_: &Source<'_>) -> bool {
    let mut missing = missing(base, mod_).peekable();
    if base.kind != Kind::Script || missing.peek().is_none() {
        return false;
    }
    let idle = mod_
        .lines
        .iter()
        .filter(|line| line.is_idle() && !line.is_blank());
    let said: Vec<&str> = idle.map(|line| line.text).collect();
    missing.any(|decl| {
        let is_said = |name: &String| said.iter().any(|text| text.contains(short(name)));
        !decl.names.iter().any(is_said)
    })
}

/// What `base` declares and `mod_` does not, but for the variables of a function.
fn missing<'s>(base: &'s Source<'_>, mod_: &'s Source<'_>) -> impl Iterator<Item = &'s Decl> {
    let there: HashSet<&str> = names(&mod_.outline).collect();
    let is_told = is_told(base, mod_);
    base.outline.decls.iter().filter(move |decl| {
        let is_own =
            is_told && matches!(decl.what, What::Holder | What::Function | What::Variables);
        is_own && !decl.names.iter().any(|name| there.contains(name.as_str()))
    })
}
