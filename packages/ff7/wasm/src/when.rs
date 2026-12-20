//! When a folder is on: its conditions over the mod's choices, and the same
//! as a list of terms, each mapping a choice to the values it accepts.
//!
//! A comparison is read as 7th Heaven's `ProfileItem.IsConfigActive` reads
//! it (`AppCore/Profile.cs`): the text is split on `=`, `!=`, `<`, `>` and
//! the operator is whatever lies between the two parts. The number is on the
//! left of its test, so `Speed < 2` holds when 2 is less than the choice's
//! value. A comparison it cannot read never holds.

use std::collections::BTreeMap;

/// The most combinations of choices a folder's terms are computed over.
pub const MOST_COMBINATIONS: u64 = 4096;

/// A comparison's operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// `=`.
    Eq,
    /// `!=`.
    Ne,
    /// `<`.
    Lt,
    /// `>`.
    Gt,
    /// `<=`.
    Le,
    /// `>=`.
    Ge,
}

impl Op {
    /// The operator `text` spells exactly, if any.
    fn read(text: &str) -> Option<Op> {
        Some(match text {
            "=" => Op::Eq,
            "!=" => Op::Ne,
            "<" => Op::Lt,
            ">" => Op::Gt,
            "<=" => Op::Le,
            ">=" => Op::Ge,
            _ => return None,
        })
    }

    /// Whether `number`, the comparison's own, stands this way to the
    /// choice's `value`.
    fn test(self, number: i64, value: i64) -> bool {
        match self {
            Op::Eq => number == value,
            Op::Ne => number != value,
            Op::Lt => number < value,
            Op::Gt => number > value,
            Op::Le => number <= value,
            Op::Ge => number >= value,
        }
    }
}

/// One comparison's text, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Comparison {
    /// It holds or not whatever the choices: an empty text always holds, one
    /// that does not split in two never does.
    Always(bool),
    /// It reads the FFNx option named after `ffnx_`.
    Ffnx(String),
    /// It reads the option `id`: the operator and the number, or none when
    /// either does not read, which never holds once the option is found.
    Option {
        /// The option's id, as written.
        id: String,
        /// The operator and the number.
        test: Option<(Op, i64)>,
    },
}

/// Reads one comparison as `IsConfigActive` does.
pub fn comparison(text: &str) -> Comparison {
    if text.trim().is_empty() {
        return Comparison::Always(true);
    }
    let parts = split(text);
    let [first, last] = parts[..] else {
        return Comparison::Always(false);
    };
    let id = first.trim();
    if let Some(prefix) = id.get(..5)
        && prefix.eq_ignore_ascii_case("ffnx_")
    {
        return Comparison::Ffnx(id[5..].to_string());
    }
    let op = text
        .get(first.len()..text.len() - last.len())
        .and_then(Op::read);
    let number = last.trim().parse::<i32>().ok().map(i64::from);
    Comparison::Option {
        id: id.to_string(),
        test: op.zip(number),
    }
}

/// `text` split as .NET's `String.Split` splits it on `=`, `!=`, `<`, `>`,
/// `<=` and `>=`, in that order, dropping empty parts: at each place the
/// first separator that matches wins, so `<=` splits as `<` then `=`.
fn split(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let (mut from, mut at) = (0, 0);
    while at < bytes.len() {
        let separator = match bytes[at] {
            b'=' | b'<' | b'>' => 1,
            b'!' if bytes.get(at + 1) == Some(&b'=') => 2,
            _ => 0,
        };
        if separator == 0 {
            at += 1;
            continue;
        }
        parts.push(&text[from..at]);
        at += separator;
        from = at;
    }
    parts.push(&text[from..]);
    parts.retain(|part| !part.is_empty());
    parts
}

/// A folder's condition over the mod's choices, by their index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expr {
    /// Holds or not, whatever the choices.
    Const(bool),
    /// `number` stands to the choice's value as `op` says.
    Cmp {
        /// The choice's index.
        choice: usize,
        /// The operator.
        op: Op,
        /// The comparison's number.
        number: i64,
    },
    /// Every child holds.
    All(Vec<Expr>),
    /// Any child holds.
    Any(Vec<Expr>),
    /// The child does not hold.
    Not(Box<Expr>),
}

impl Expr {
    /// Whether it holds when each choice `c` has the value `values[c]`.
    fn holds(&self, values: &[i64]) -> bool {
        match self {
            Expr::Const(held) => *held,
            Expr::Cmp { choice, op, number } => op.test(*number, values[*choice]),
            Expr::All(children) => children.iter().all(|c| c.holds(values)),
            Expr::Any(children) => children.iter().any(|c| c.holds(values)),
            Expr::Not(child) => !child.holds(values),
        }
    }

    /// Adds the choices it reads to `out`.
    fn choices(&self, out: &mut Vec<usize>) {
        match self {
            Expr::Const(_) => {}
            Expr::Cmp { choice, .. } => out.push(*choice),
            Expr::All(children) | Expr::Any(children) => {
                children.iter().for_each(|c| c.choices(out));
            }
            Expr::Not(child) => child.choices(out),
        }
    }
}

/// One term: each choice it names, by index, with the indices of the values
/// it accepts, both ascending. It holds when every choice it names has one
/// of them.
pub type Term = Vec<(usize, Vec<usize>)>;

/// `expr` as terms any one of which holds exactly when it does. `offered`
/// holds each choice's values, none empty. No term: it never holds; one
/// empty term: it always does. Fails with the number of combinations when
/// the choices it reads have more than [`MOST_COMBINATIONS`].
pub fn terms(expr: &Expr, offered: &[Vec<i64>]) -> Result<Vec<Term>, u64> {
    let mut read = Vec::new();
    expr.choices(&mut read);
    read.sort_unstable();
    read.dedup();
    let combinations = read
        .iter()
        .try_fold(1u64, |product, &c| {
            product.checked_mul(offered[c].len() as u64)
        })
        .unwrap_or(u64::MAX);
    if combinations > MOST_COMBINATIONS {
        return Err(combinations);
    }
    // Every combination, the last choice turning fastest.
    let mut values = vec![0; offered.len()];
    let mut pick = vec![0usize; read.len()];
    let mut terms: Vec<Term> = Vec::new();
    loop {
        for (&c, &v) in read.iter().zip(&pick) {
            values[c] = offered[c][v];
        }
        if expr.holds(&values) {
            terms.push(
                read.iter()
                    .zip(&pick)
                    .map(|(&c, &v)| (c, vec![v]))
                    .collect(),
            );
        }
        let Some(turned) = (0..read.len())
            .rev()
            .find(|&k| pick[k] + 1 < offered[read[k]].len())
        else {
            break;
        };
        pick[turned] += 1;
        pick[turned + 1..].iter_mut().for_each(|v| *v = 0);
    }
    if terms.len() as u64 == combinations {
        return Ok(vec![Vec::new()]);
    }
    merge(&mut terms);
    // A choice a term accepts every value of tests nothing.
    for term in &mut terms {
        term.retain(|(c, accepted)| accepted.len() < offered[*c].len());
    }
    terms.dedup();
    Ok(terms)
}

/// Merges terms that differ in one choice's values, until none do.
fn merge(terms: &mut Vec<Term>) {
    let mut merged = true;
    while merged {
        merged = false;
        let mut i = 0;
        while i < terms.len() {
            let mut j = i + 1;
            while j < terms.len() {
                match differs_in_one(&terms[i], &terms[j]) {
                    Some(k) => {
                        let other = terms.remove(j);
                        let accepted = &mut terms[i][k].1;
                        accepted.extend_from_slice(&other[k].1);
                        accepted.sort_unstable();
                        accepted.dedup();
                        merged = true;
                        j = i + 1;
                    }
                    None => j += 1,
                }
            }
            i += 1;
        }
    }
}

/// The place of the one choice whose values `a` and `b` differ in, or of the
/// first when they differ in none. Both name the same choices.
fn differs_in_one(a: &Term, b: &Term) -> Option<usize> {
    let mut differ = (0..a.len()).filter(|&k| a[k].1 != b[k].1);
    match (differ.next(), differ.next()) {
        (Some(k), None) => Some(k),
        (None, _) => Some(0),
        (Some(_), Some(_)) => None,
    }
}

/// Terms as the Mod JSON writes them: each choice's id to its value ids.
pub fn json(
    terms: &[Term],
    ids: &[String],
    values: &[Vec<String>],
) -> Vec<BTreeMap<String, Vec<String>>> {
    terms
        .iter()
        .map(|term| {
            term.iter()
                .map(|(c, accepted)| {
                    (
                        ids[*c].clone(),
                        accepted.iter().map(|&v| values[*c][v].clone()).collect(),
                    )
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `choice op number`.
    fn cmp(choice: usize, op: Op, number: i64) -> Expr {
        Expr::Cmp { choice, op, number }
    }

    #[test]
    fn a_comparison_reads_as_is_config_active_reads_it() {
        let option = |id: &str, test| Comparison::Option {
            id: id.into(),
            test,
        };
        assert_eq!(comparison(" ui = 1 "), option("ui", Some((Op::Eq, 1))));
        assert_eq!(comparison("ui<=2"), option("ui", Some((Op::Le, 2))));
        assert_eq!(comparison("ui != -3"), option("ui", Some((Op::Ne, -3))));
        assert_eq!(comparison("  "), Comparison::Always(true));
        // AND is no operator of its: three parts never hold.
        assert_eq!(comparison("a = 1 AND b = 2"), Comparison::Always(false));
        assert_eq!(comparison("ui == 1"), option("ui", None));
        assert_eq!(comparison("ui = x"), option("ui", None));
        assert_eq!(
            comparison("FFNX_enable_lighting = 1"),
            Comparison::Ffnx("enable_lighting".into())
        );
    }

    #[test]
    fn the_number_stands_on_the_left_of_its_test() {
        // `ui < 2` holds when 2 < ui.
        assert!(cmp(0, Op::Lt, 2).holds(&[3]));
        assert!(!cmp(0, Op::Lt, 2).holds(&[1]));
        assert!(cmp(0, Op::Ge, 2).holds(&[1]));
    }

    #[test]
    fn terms_list_the_values_that_turn_a_folder_on() {
        let offered = vec![vec![0, 1, 2], vec![0, 1]];
        // ui = 1
        assert_eq!(
            terms(&cmp(0, Op::Eq, 1), &offered),
            Ok(vec![vec![(0, vec![1])]])
        );
        // ui != 1: the values merge into one term.
        assert_eq!(
            terms(&cmp(0, Op::Ne, 1), &offered),
            Ok(vec![vec![(0, vec![0, 2])]])
        );
        // ui = 1 or b = 1: the first term accepts every value of ui, so it
        // drops ui.
        let or = Expr::Any(vec![cmp(0, Op::Eq, 1), cmp(1, Op::Eq, 1)]);
        let expected = vec![vec![(1, vec![1])], vec![(0, vec![1]), (1, vec![0])]];
        assert_eq!(terms(&or, &offered), Ok(expected));
        // ui = 1 and not b = 1
        let and = Expr::All(vec![
            cmp(0, Op::Eq, 1),
            Expr::Not(Box::new(cmp(1, Op::Eq, 1))),
        ]);
        assert_eq!(
            terms(&and, &offered),
            Ok(vec![vec![(0, vec![1]), (1, vec![0])]])
        );
        assert_eq!(terms(&Expr::Const(true), &offered), Ok(vec![vec![]]));
        assert_eq!(terms(&cmp(0, Op::Eq, 7), &offered), Ok(vec![]));
        let always = Expr::Any(vec![cmp(1, Op::Eq, 0), cmp(1, Op::Eq, 1)]);
        assert_eq!(terms(&always, &offered), Ok(vec![vec![]]));
    }

    #[test]
    fn too_many_combinations_are_refused() {
        let offered = vec![(0..100).collect::<Vec<i64>>(); 2];
        let both = Expr::All(vec![cmp(0, Op::Eq, 1), cmp(1, Op::Eq, 1)]);
        assert_eq!(terms(&both, &offered), Err(10_000));
    }
}
