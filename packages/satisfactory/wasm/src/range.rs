//! Ranges of versions, as npm and SML write them (`^3.1.0`, `1.x || >=2.4`), and
//! as umodm does (SPEC §12): `>=`, `<=`, `>`, `<` and `=`, a space for and, `||`
//! for or.

use std::cmp::Ordering;

/// A version as umodm orders them: dotted numbers, then maybe a pre-release,
/// which comes before the version without it, an empty one before every other.
#[derive(Clone, Debug)]
pub struct Version {
    numbers: Vec<u64>,
    pre: Option<String>,
    /// As written, without the `v` in front.
    text: String,
}

impl Version {
    /// The version `text` holds, when umodm reads it.
    pub fn read(text: &str) -> Option<Self> {
        let partial = Partial::read(text)?;
        (!partial.is_open).then_some(partial.version)
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// What comes before every version from `numbers` on, its previews too.
    fn before(mut numbers: Vec<u64>) -> Self {
        pad(&mut numbers);
        Self {
            text: format!("{}-", joined(&numbers)),
            numbers,
            pre: Some(String::new()),
        }
    }

    /// The same with the numbers it leaves out.
    fn whole(mut self) -> Self {
        if self.numbers.len() < 3 && self.pre.is_none() {
            pad(&mut self.numbers);
            self.text = joined(&self.numbers);
        }
        self
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let length = self.numbers.len().max(other.numbers.len());
        let number = |version: &Self, at: usize| version.numbers.get(at).copied().unwrap_or(0);
        let numbers = (0..length).map(|at| number(self, at).cmp(&number(other, at)));
        let parts = |pre: &str| -> Vec<(Option<u64>, String)> {
            // A number comes before a word.
            let parts = pre.split('.').filter(|part| !part.is_empty());
            parts
                .map(|part| (part.parse().ok(), part.to_owned()))
                .collect()
        };
        let pre = || match (&self.pre, &other.pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(ours), Some(theirs)) => {
                let (ours, theirs) = (parts(ours), parts(theirs));
                let each = ours.iter().zip(&theirs).map(|(a, b)| match (a.0, b.0) {
                    (Some(a), Some(b)) => a.cmp(&b),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => a.1.cmp(&b.1),
                });
                first(each).then(ours.len().cmp(&theirs.len()))
            }
        };
        first(numbers).then_with(pre)
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Version {}

fn first(mut orders: impl Iterator<Item = Ordering>) -> Ordering {
    orders
        .find(|order| order.is_ne())
        .unwrap_or(Ordering::Equal)
}

fn pad(numbers: &mut Vec<u64>) {
    numbers.resize(numbers.len().max(3), 0);
}

fn joined(numbers: &[u64]) -> String {
    let numbers: Vec<String> = numbers.iter().map(u64::to_string).collect();
    numbers.join(".")
}

/// A version of a range, which may leave its last numbers out: `1.2`, `1.x`, `*`.
struct Partial {
    version: Version,
    /// Whether an `x` or a `*` stands for the numbers it leaves out.
    is_open: bool,
}

impl Partial {
    fn read(text: &str) -> Option<Self> {
        let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
        let (rest, build) = match text.split_once('+') {
            Some((rest, build)) => (rest, Some(build)),
            None => (text, None),
        };
        let (dotted, pre) = match rest.split_once('-') {
            Some((dotted, pre)) => (dotted, Some(pre)),
            None => (rest, None),
        };
        let plain = |text: &str| {
            !text.is_empty()
                && text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        };
        if ![pre, build].into_iter().flatten().all(plain) {
            return None;
        }
        let mut numbers = Vec::new();
        let mut is_open = false;
        for part in dotted.split('.') {
            if matches!(part, "x" | "X" | "*") {
                is_open = true;
            } else if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            } else {
                let number = part.parse().ok()?;
                if !is_open {
                    numbers.push(number);
                }
            }
        }
        if is_open && (pre.is_some() || build.is_some()) {
            return None;
        }
        let text = if is_open {
            joined(&numbers)
        } else {
            text.to_owned()
        };
        let pre = pre.map(str::to_owned);
        Some(Self {
            version: Version { numbers, pre, text },
            is_open,
        })
    }

    fn numbers(&self) -> &[u64] {
        &self.version.numbers
    }

    /// Whether it leaves a number out, so that it stands for several versions.
    fn is_short(&self) -> bool {
        self.is_open || self.numbers().len() < 3 && self.version.pre.is_none()
    }

    /// The version after all those with its numbers up to the one at `last`.
    fn next(&self, last: usize) -> Option<Version> {
        let mut numbers = self.numbers().get(..=last)?.to_vec();
        numbers[last] = numbers[last].checked_add(1)?;
        Some(Version::before(numbers))
    }
}

/// A place between two versions: just before one, or just after it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Cut {
    version: Version,
    is_after: bool,
}

fn before(version: Version) -> Option<Cut> {
    Some(Cut {
        version,
        is_after: false,
    })
}

fn after(version: Version) -> Option<Cut> {
    Some(Cut {
        version,
        is_after: true,
    })
}

/// The versions between two places; none is the first version, or the last.
#[derive(Clone, Debug, Default)]
struct Span {
    from: Option<Cut>,
    to: Option<Cut>,
}

impl Span {
    /// The versions in both; none when there are none.
    fn and(self, other: Self) -> Option<Self> {
        let to = match (self.to, other.to) {
            (Some(ours), Some(theirs)) => Some(ours.min(theirs)),
            (ours, theirs) => ours.or(theirs),
        };
        // No place comes before every other.
        let from = self.from.max(other.from);
        let is_empty = matches!((&from, &to), (Some(from), Some(to)) if from >= to);
        (!is_empty).then_some(Self { from, to })
    }

    fn text(&self) -> String {
        if let (Some(from), Some(to)) = (&self.from, &self.to)
            && from.version == to.version
        {
            return format!("={}", from.version.text);
        }
        let from = self.from.as_ref().map(|cut| {
            let sign = if cut.is_after { ">" } else { ">=" };
            format!("{sign}{}", cut.version.text)
        });
        let to = self.to.as_ref().map(|cut| {
            let sign = if cut.is_after { "<=" } else { "<" };
            format!("{sign}{}", cut.version.text)
        });
        let both: Vec<String> = from.into_iter().chain(to).collect();
        both.join(" ")
    }
}

/// The versions one of its spans holds, the lowest first, none touching another.
#[derive(Debug)]
pub struct Range(Vec<Span>);

impl Range {
    /// The range `text` writes; none when it is no range, or one no version is in.
    pub fn read(text: &str) -> Option<Self> {
        let mut spans = Vec::new();
        for all in text.split("||") {
            spans.extend(alternative(all)?);
        }
        spans.sort_by(|a, b| a.from.cmp(&b.from));
        let mut out: Vec<Span> = Vec::new();
        for span in spans {
            match out.last_mut() {
                Some(last) if last.to.is_none() || span.from <= last.to => {
                    if last.to.is_some() && (span.to.is_none() || span.to > last.to) {
                        last.to = span.to;
                    }
                }
                _ => out.push(span),
            }
        }
        (!out.is_empty()).then_some(Self(out))
    }

    /// It as a requirement of umodm's; none when it takes every version.
    pub fn inside(&self) -> Option<String> {
        written(&self.0)
    }

    /// The versions it leaves out, as a requirement; none when it takes them all.
    pub fn outside(&self) -> Option<String> {
        let mut out = Vec::new();
        let mut from = None;
        for span in &self.0 {
            if span.from.is_some() {
                let to = span.from.clone();
                out.push(Span { from, to });
            }
            from = span.to.clone();
        }
        if from.is_some() {
            out.push(Span { from, to: None });
        }
        written(&out)
    }
}

fn written(spans: &[Span]) -> Option<String> {
    let texts: Vec<String> = spans.iter().map(Span::text).collect();
    (!texts.iter().all(String::is_empty)).then(|| texts.join(" || "))
}

/// The signs of a comparison, the longest first.
const SIGNS: [&str; 8] = [">=", "<=", "~>", ">", "<", "=", "^", "~"];

/// The versions that meet every comparison of `text`; an inner none when no
/// version does, an outer one when it cannot be read.
fn alternative(text: &str) -> Option<Option<Span>> {
    let mut words = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .peekable();
    let mut all = Some(Span::default());
    while let Some(word) = words.next() {
        let sign = SIGNS.iter().find(|sign| word.starts_with(**sign));
        let sign = sign.copied().unwrap_or("");
        let version = match &word[sign.len()..] {
            // A space after the sign.
            "" => words.next()?,
            version => version,
        };
        let version = Partial::read(version)?;
        let span = if sign.is_empty() && words.next_if_eq(&"-").is_some() {
            let last = compared("<=", Partial::read(words.next()?)?)?;
            compared(">=", version)?.and(last)
        } else {
            Some(compared(sign, version)?)
        };
        all = all.zip(span).and_then(|(all, span)| all.and(span));
    }
    Some(all)
}

/// The versions `sign` and a version stand for.
fn compared(sign: &str, it: Partial) -> Option<Span> {
    let Some(last) = it.numbers().len().checked_sub(1) else {
        // `*`: every version, and none is above or below them all.
        return (!matches!(sign, ">" | "<")).then(Span::default);
    };
    let (from, to) = match sign {
        ">=" => (before(it.version), None),
        ">" if it.is_short() => {
            // Above all of 1.2 is 1.3, not its previews.
            let mut next = it.next(last)?;
            next.pre = None;
            next.text = joined(&next.numbers);
            (before(next), None)
        }
        ">" => (after(it.version), None),
        "<" if it.is_short() => (None, before(Version::before(it.version.numbers))),
        "<" => (None, before(it.version)),
        "<=" if it.is_short() => (None, before(it.next(last)?)),
        "<=" => (None, after(it.version)),
        // The first number that is not 0 stays.
        "^" => {
            let kept = it.numbers().iter().take(3).position(|number| *number > 0);
            let next = it.next(kept.unwrap_or(last.min(2)))?;
            (before(it.version.whole()), before(next))
        }
        "~" | "~>" => {
            let next = it.next(last.min(1))?;
            (before(it.version.whole()), before(next))
        }
        _ if it.is_short() => {
            let next = it.next(last)?;
            (before(it.version.whole()), before(next))
        }
        _ => (before(it.version.clone()), after(it.version)),
    };
    // Every version is at least 0.
    let from = from.filter(|cut| cut.version.numbers.iter().any(|number| *number > 0));
    Some(Span { from, to })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What umodm is told to take for `text`; empty for every version.
    fn inside(text: &str) -> String {
        let range = Range::read(text).unwrap_or_else(|| panic!("{text:?} was not read"));
        range.inside().unwrap_or_default()
    }

    #[test]
    fn each_form_of_a_range_is_written_as_umodm_reads_it() {
        for (text, expected) in [
            // Comparisons, and what a short version stands for.
            (">=520140", ">=520140"),
            (">= 3.1.0", ">=3.1.0"),
            ("<= 2.1.0 > v1.0.0", ">1.0.0 <=2.1.0"),
            (">1.2", ">=1.3.0"),
            ("<=1.2", "<1.3.0-"),
            ("<2", "<2.0.0-"),
            ("<2.0.0", "<2.0.0"),
            ("1.2.3", "=1.2.3"),
            ("=v1.2.3-beta.1", "=1.2.3-beta.1"),
            // The caret keeps the first number that is not 0.
            ("^3.1.0", ">=3.1.0 <4.0.0-"),
            ("^ v3.1", ">=3.1.0 <4.0.0-"),
            ("^3.x", ">=3.0.0 <4.0.0-"),
            ("^0.2.3", ">=0.2.3 <0.3.0-"),
            ("^0.0.3", ">=0.0.3 <0.0.4-"),
            ("^0.0", "<0.1.0-"),
            ("^0", "<1.0.0-"),
            ("^1.2.3-beta.2", ">=1.2.3-beta.2 <2.0.0-"),
            // The tilde keeps the second.
            ("~1.2.3", ">=1.2.3 <1.3.0-"),
            ("~1.2", ">=1.2.0 <1.3.0-"),
            ("~1", ">=1.0.0 <2.0.0-"),
            ("~0.2.3", ">=0.2.3 <0.3.0-"),
            ("1.2.x", ">=1.2.0 <1.3.0-"),
            ("1.*", ">=1.0.0 <2.0.0-"),
            ("1.X.X", ">=1.0.0 <2.0.0-"),
            ("1.2", ">=1.2.0 <1.3.0-"),
            ("1.2.3 - 2.3.4", ">=1.2.3 <=2.3.4"),
            ("1.2 - 2.3", ">=1.2 <2.4.0-"),
            // Several at once.
            (">=1.0.0, <2.0.0", ">=1.0.0 <2.0.0"),
            (">=1.0.0,<2.0.0", ">=1.0.0 <2.0.0"),
            ("^1.0.0 >=1.4.0", ">=1.4.0 <2.0.0-"),
            ("^3.0.0 || ^1.2.0", ">=1.2.0 <2.0.0- || >=3.0.0 <4.0.0-"),
            ("1.0.0||>=2 <1 || 1.1.0", "=1.0.0 || =1.1.0"),
            ("^1.2.0 || ^1.0.0", ">=1.0.0 <2.0.0-"),
        ] {
            assert_eq!(inside(text), expected, "{text:?}");
        }
    }

    #[test]
    fn some_ranges_take_every_version() {
        for text in [
            "",
            " ",
            "*",
            "x",
            ">=0.0.0",
            ">=0",
            ">=*",
            "^*",
            "1.0.0 ||",
            "<2 || >=1",
        ] {
            assert_eq!(inside(text), "", "{text:?}");
            assert_eq!(Range::read(text).unwrap().outside(), None, "{text:?}");
        }
    }

    #[test]
    fn what_is_no_range_is_not_read() {
        for text in [
            "latest",
            "^",
            ">=",
            "1..2",
            "!=1.0.0",
            "1.0.0 -",
            "- 1.0.0",
            ">=1.0.0<2.0.0",
            "1.0-",
            ">*",
            ">2.0.0 <1.0.0",
            "^99999999999999999999",
            "1.0 | 2.0",
        ] {
            assert!(Range::read(text).is_none(), "{text:?}");
        }
    }

    #[test]
    fn what_a_range_leaves_out_is_a_requirement_too() {
        for (text, expected) in [
            ("^1.2.0", "<1.2.0 || >=2.0.0-"),
            (">=1.2.0", "<1.2.0"),
            ("<=1.2.0", ">1.2.0"),
            ("1.2.0", "<1.2.0 || >1.2.0"),
            ("^0.0", ">=0.1.0-"),
            // The previews of 2.0.0 come after 1.x and before 2.0.0.
            ("^1.0.0 || ^2.0.0", "<1.0.0 || >=2.0.0- <2.0.0 || >=3.0.0-"),
        ] {
            let range = Range::read(text).unwrap();
            assert_eq!(range.outside().as_deref(), Some(expected), "{text:?}");
        }
    }

    #[test]
    fn versions_order_as_umodm_orders_them() {
        let ascending = [
            "0.9",
            "1.2-0",
            "1.2-2",
            "1.2-10",
            "1.2-alpha",
            "1.2-alpha.1",
            "1.2-beta",
            "1.2",
            "1.2.0.1",
            "1.10",
        ];
        let read = |text: &str| Version::read(text).unwrap();
        for pair in ascending.windows(2) {
            assert!(read(pair[0]) < read(pair[1]), "{pair:?}");
        }
        assert!(Version::before(vec![1, 2]) < read("1.2-0"));
        assert_eq!(read("1.0.0+a"), read("v1"));
        for text in ["", "1.x", "beta 2", "1.0-", "1.0 b", "%V%"] {
            assert!(Version::read(text).is_none(), "{text:?}");
        }
    }
}
