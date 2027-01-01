//! Merges of what several mods change of one text file: each change against the game's
//! own file, as small as it can be told by itself, and all of them together in one.
//!
//! Where two mods change one place, the one that comes later has it. What that takes
//! from the other goes whole: the part that opens with the part that closes, and what
//! uses a name with the name.

mod edits;
mod lines;
mod outline;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Serialize;

pub use edits::hash;
use edits::{Edit, New, Source, declared, edits, is_older};
pub use lines::Kind;
use outline::{Outline, What};

use crate::text::line_end;

/// One change, as a plan compares it with those of other mods (SPEC §7 *Merged
/// records*).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub name: String,
    pub from: u32,
    pub to: u32,
    #[serde(rename = "as")]
    pub makes: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub adds: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
}

/// What a mod's copy of a file says of the game's own.
#[derive(Debug)]
pub struct Told {
    pub changes: Vec<Change>,
    /// Whether it is a copy of the file of an older game.
    pub is_older: bool,
}

/// What `text`, a mod's copy of the game's `base`, changes of it; `file` names one
/// that is of nothing in particular.
pub fn told(base: &str, text: &str, kind: Kind, file: &str) -> Told {
    let (base, own) = (Source::of(base, kind), Source::of(text, kind));
    let changes = edits(&base, &own).into_iter().map(|edit| Change {
        name: match edit.name.is_empty() {
            true => file.to_owned(),
            false => edit.name,
        },
        from: edit.from,
        to: edit.to,
        makes: format!("{:x}", edit.makes),
        adds: { edit.adds.iter() }
            .map(|(name, is)| format!("{name}={is}"))
            .collect(),
        group: edit.group,
    });
    Told {
        changes: changes.collect(),
        is_older: is_older(&base, &own),
    }
}

/// What a mod's file the game has none of says: whole, it is one change.
pub fn told_whole(text: &str, kind: Kind, file: &str) -> Vec<Change> {
    let own = Source::of(text, kind);
    vec![Change {
        name: file.to_owned(),
        from: 0,
        to: 1,
        makes: format!("{:x}", hash(own.lines.iter().flat_map(|line| line.code()))),
        adds: Vec::new(),
        group: None,
    }]
}

/// The game's `base` with what each of `texts`, the mods' copies of it, changes: the
/// last wins a place several change. `left` hears of what it had to leave out besides,
/// to keep a file the game reads.
pub fn merge(base: &str, texts: &[&str], kind: Kind, left: &mut dyn FnMut(String)) -> String {
    let end = line_end(base);
    let source = Source::of(base, kind);
    let sources: Vec<Source<'_>> = texts.iter().map(|text| Source::of(text, kind)).collect();
    let mut all: Vec<Vec<Edit<'_>>> = sources.iter().map(|own| edits(&source, own)).collect();
    loop {
        let kept = choose(&all);
        let merged = put(&source, &kept, base, end);
        let Some(fault) = fault(&source, &sources, &merged, kind) else {
            return merged;
        };
        // The first mod that changes the part that is wrong keeps none of it; the
        // first of all, where that is none.
        let is_in = |edit: &Edit<'_>| {
            let names = std::iter::once(&edit.name).chain(edit.adds.iter().map(|(name, _)| name));
            { names }.any(|name| *name == fault.part || name.starts_with(&fault.inside))
        };
        let mut own = all.iter().enumerate();
        let by = own
            .find(|(_, edits)| edits.iter().any(is_in))
            .map(|(at, _)| at);
        match by {
            Some(by) => all[by].retain(|edit| !is_in(edit)),
            None => match all.iter_mut().find(|edits| !edits.is_empty()) {
                Some(edits) => edits.clear(),
                None => return base.to_owned(),
            },
        }
        left(format!(
            "{} ({}): mod {by:?} left out",
            fault.part, fault.why
        ));
    }
}

/// The changes of `all` that hold, each with the place of its mod: all of the last's,
/// and of each before it those that none after it stands in the way of.
fn choose<'e, 't>(all: &'e [Vec<Edit<'t>>]) -> Vec<(usize, &'e Edit<'t>)> {
    let mut kept: Vec<(usize, &Edit<'_>)> = Vec::new();
    let mut names: HashMap<&str, &str> = HashMap::new();
    for (by, edits) in all.iter().enumerate().rev() {
        let clashes = |edit: &Edit<'_>| {
            let other = |other: &Edit<'_>| {
                let one = (edit.from, edit.to, edit.makes) == (other.from, other.to, other.makes);
                edit.from < other.to && other.from < edit.to && !one
            };
            let mut added = edit.adds.iter();
            added.any(|(name, is)| names.get(name.as_str()).is_some_and(|other| other != is))
                || kept.iter().any(|(_, own)| other(own))
        };
        let mut lost: Vec<bool> = edits.iter().map(clashes).collect();
        loop {
            let groups: HashSet<u32> = { edits.iter().zip(&lost) }
                .filter(|(_, lost)| **lost)
                .filter_map(|(edit, _)| edit.group)
                .collect();
            // What it declares otherwise than another mod does is that one's now, and
            // none of its own code knows it.
            let gone: HashSet<&str> = { edits.iter().zip(&lost) }
                .filter(|(_, lost)| **lost)
                .flat_map(|(edit, _)| edit.adds.iter().zip(&edit.short))
                .filter(|((name, is), _)| names.get(name.as_str()).is_none_or(|own| own != is))
                .map(|(_, short)| short.as_str())
                .collect();
            let falls = |edit: &Edit<'_>| {
                edit.group.is_some_and(|group| groups.contains(&group))
                    || gone.iter().any(|name| edit.words.contains(name))
            };
            let mut more = false;
            for (edit, lost) in edits.iter().zip(&mut lost) {
                if !*lost && falls(edit) {
                    (*lost, more) = (true, true);
                }
            }
            if !more {
                break;
            }
        }
        let held: Vec<&Edit<'_>> = { edits.iter().zip(&lost) }
            .filter(|(_, lost)| !**lost)
            .map(|(edit, _)| edit)
            .collect();
        for edit in &held {
            for (name, is) in &edit.adds {
                names.entry(name).or_insert(is);
            }
        }
        kept.extend(held.into_iter().map(|edit| (by, edit)));
    }
    kept
}

/// The text of `source` once the changes `kept` are made.
fn put(source: &Source<'_>, kept: &[(usize, &Edit<'_>)], base: &str, end: &str) -> String {
    let count = source.lines.len();
    // By line: what goes before it, in the mods' order, with the variables first.
    let mut before: BTreeMap<usize, Vec<(bool, usize, usize)>> = BTreeMap::new();
    let mut instead: HashMap<usize, (usize, &[Cow<'_, str>])> = HashMap::new();
    let mut pieces: BTreeMap<usize, BTreeMap<(usize, usize), &str>> = BTreeMap::new();
    for (own, (by, edit)) in kept.iter().enumerate() {
        match &edit.new {
            New::Variables { at, .. } => {
                before.entry(*at).or_default().push((false, *by, own));
            }
            New::Lines { at, .. } if at.is_empty() => {
                before.entry(at.start).or_default().push((true, *by, own));
            }
            New::Lines { at, lines } => {
                instead.insert(at.start, (at.end, lines));
            }
            New::Piece { line, at, text } => {
                let pieces = pieces.entry(*line).or_default();
                pieces.insert((at.start, at.end), text);
            }
        }
    }
    let mut out: Vec<Cow<'_, str>> = Vec::with_capacity(count + kept.len());
    // Two mods may add one thing at one place: it is there once.
    let mut there: HashSet<&str> = HashSet::new();
    let mut same: HashSet<(u32, u64)> = HashSet::new();
    let mut line = 0;
    while line <= count {
        if let Some(added) = before.get_mut(&line) {
            added.sort_unstable();
            for &(_, _, own) in added.iter() {
                let edit = kept[own].1;
                let known = |(name, _): &(String, String)| there.contains(name.as_str());
                let all = !edit.adds.is_empty() && edit.adds.iter().all(known);
                match &edit.new {
                    New::Variables { names, is, .. } => {
                        let own = names.iter().zip(&edit.adds);
                        let new = own.filter(|(_, added)| !known(added));
                        let new: Vec<&str> = new.map(|(name, _)| name.as_str()).collect();
                        if !new.is_empty() {
                            out.push(Cow::Owned(declared(&new, is)));
                        }
                    }
                    New::Lines { lines, .. } if !all && same.insert((edit.from, edit.makes)) => {
                        out.extend(lines.iter().cloned());
                    }
                    _ => {}
                }
                there.extend(edit.adds.iter().map(|(name, _)| name.as_str()));
            }
        }
        if line == count {
            break;
        }
        if let Some((to, lines)) = instead.get(&line) {
            out.extend(lines.iter().cloned());
            line = *to;
            continue;
        }
        let mut text = Cow::Borrowed(source.lines[line].text);
        for ((from, to), new) in pieces.get(&line).into_iter().flatten().rev() {
            text.to_mut().replace_range(from..to, new);
        }
        out.push(text);
        line += 1;
    }
    // A comment that goes on in more lines is one, with what ends them in its mod.
    for text in out.iter_mut().filter(|text| text.contains('\n')) {
        *text = Cow::Owned(text.replace("\r\n", "\n").replace('\n', end));
    }
    let mut out = out.join(end);
    if base.ends_with('\n') || base.is_empty() {
        out.push_str(end);
    }
    out
}

/// What the game could not read in a merged file.
struct Fault {
    /// The part it is in.
    part: String,
    /// What the names inside that part start with.
    inside: String,
    why: &'static str,
}

/// The first part of `merged` the game could not read, where it reads those of `base`
/// and of `mods`: one left open, or something declared twice or too late.
fn fault(base: &Source<'_>, mods: &[Source<'_>], merged: &str, kind: Kind) -> Option<Fault> {
    let merged = Source::of(merged, kind);
    let is_fine = |open: i32| open == 0 || base.outline.open == open;
    if !is_fine(merged.outline.open) && mods.iter().all(|own| own.outline.open == 0) {
        let part = first_open(base, &merged);
        return Some(Fault {
            inside: format!("{part}:"),
            part,
            why: "its parts do not close",
        });
    }
    let twice = |outline: &Outline| -> BTreeSet<String> {
        let mut seen = HashSet::new();
        let names = outline.decls.iter().flat_map(|decl| &decl.names);
        names.filter(|name| !seen.insert(*name)).cloned().collect()
    };
    let mut known = twice(&base.outline);
    known.extend(mods.iter().flat_map(|own| twice(&own.outline)));
    if let Some(name) = twice(&merged.outline)
        .into_iter()
        .find(|name| !known.contains(name))
    {
        let part = name.split(':').next().unwrap_or(&name).to_owned();
        return Some(Fault {
            inside: format!("{part}:"),
            part,
            why: "it declares one name twice",
        });
    }
    if kind != Kind::Script {
        return None;
    }
    let mut known = late(base);
    known.extend(mods.iter().flat_map(late));
    let late = late(&merged).into_iter().find(|name| !known.contains(name));
    late.map(|part| Fault {
        inside: format!("{part}:"),
        part,
        why: "it declares a variable after its code",
    })
}

/// The function of `base` that takes in the ones after it in `merged`, where its parts
/// do not close.
fn first_open(base: &Source<'_>, merged: &Source<'_>) -> String {
    let there: HashSet<&String> = { merged.outline.decls.iter() }
        .filter_map(|decl| decl.names.first())
        .collect();
    let functions = base.outline.decls.iter();
    let functions = functions.filter(|decl| decl.what == What::Function);
    let names: Vec<&String> = functions.map(|decl| &decl.names[0]).collect();
    let lost = names.iter().position(|name| !there.contains(name));
    let holds = lost.unwrap_or(names.len()).checked_sub(1);
    holds.map_or_else(String::new, |at| names[at].clone())
}

/// The functions that declare a variable after code of theirs.
fn late(source: &Source<'_>) -> BTreeSet<String> {
    let decls = &source.outline.decls;
    let mut found = BTreeSet::new();
    for (at, decl) in decls.iter().enumerate() {
        if decl.what != What::Function {
            continue;
        }
        let locals = decls
            .iter()
            .skip(at + 1)
            .take_while(|it| it.within == Some(at));
        let locals: Vec<_> = locals.collect();
        let Some(last) = locals.iter().map(|it| it.to).max() else {
            continue;
        };
        let body =
            (decl.from..last).find(|&line| source.lines[line].code().any(|token| token == "{"));
        let Some(body) = body else { continue };
        let is_local = |line: usize| locals.iter().any(|it| it.from <= line && line < it.to);
        let own = (body + 1..last).any(|line| !source.lines[line].is_idle() && !is_local(line));
        if own {
            found.insert(decl.names[0].clone());
        }
    }
    found
}

#[cfg(test)]
mod tests;
