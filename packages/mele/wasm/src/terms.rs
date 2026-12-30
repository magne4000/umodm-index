//! Conditions over a mod's choices and facts, as umodm reads them (SPEC §5):
//! a list of terms, of which one must hold, each naming the values every
//! choice or fact it lists may have.

use std::collections::BTreeMap;

pub type Terms = Vec<BTreeMap<String, Vec<String>>>;

pub fn always() -> Terms {
    vec![BTreeMap::new()]
}

pub fn never() -> Terms {
    Vec::new()
}

pub fn is_always(terms: &Terms) -> bool {
    terms.iter().any(BTreeMap::is_empty)
}

/// Holds while `id` has the value `value`.
pub fn is(id: &str, value: &str) -> Terms {
    vec![BTreeMap::from([(id.to_owned(), vec![value.to_owned()])])]
}

/// Holds while both do.
pub fn and(a: &Terms, b: &Terms) -> Terms {
    let mut out = Terms::new();
    for a in a {
        for b in b {
            let mut term = a.clone();
            for (id, accepted) in b {
                let known = term.entry(id.clone()).or_insert_with(|| accepted.clone());
                known.retain(|value| accepted.contains(value));
            }
            if term.values().all(|accepted| !accepted.is_empty()) && !out.contains(&term) {
                out.push(term);
            }
        }
    }
    out
}

/// Holds while one of them does.
pub fn or(mut a: Terms, b: Terms) -> Terms {
    if is_always(&a) || is_always(&b) {
        return always();
    }
    for term in b {
        if !a.contains(&term) {
            a.push(term);
        }
    }
    a
}

/// Holds while `terms` do not; `values` lists those each id can have.
pub fn not(terms: &Terms, values: &BTreeMap<String, Vec<String>>) -> Terms {
    terms.iter().fold(always(), |out, term| {
        let other = term.iter().map(|(id, accepted)| {
            let mut left = values.get(id).cloned().unwrap_or_default();
            left.retain(|value| !accepted.contains(value));
            BTreeMap::from([(id.clone(), left)])
        });
        and(&out, &other.collect())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_condition_and_its_opposite_never_both_hold() {
        let values = BTreeMap::from([
            ("a".to_owned(), vec!["1".to_owned(), "2".into(), "3".into()]),
            ("b".to_owned(), vec!["yes".to_owned(), "no".into()]),
        ]);
        let both = and(&is("a", "1"), &is("b", "yes"));
        let opposite = not(&both, &values);
        assert_eq!(opposite.len(), 2);
        assert_eq!(and(&both, &opposite), never());
        assert_eq!(not(&always(), &values), never());
        assert_eq!(not(&never(), &values), always());
        assert_eq!(or(is("a", "1"), always()), always());
    }
}
