//! Version constraints as the loaders write them, as umodm's requirements
//! (umodm's SPEC §12 `depends`): comparisons separated by spaces, which all
//! hold, or lists of them separated by `||`, one of which does.
//!
//! Fabric's are `VersionPredicateParser` and `SemanticVersionImpl` of
//! FabricMC/fabric-loader; Quilt's are RFC 2 of QuiltMC/rfcs
//! (`0002-quilt.mod.json.md`, "Version specifier"); Forge's and NeoForge's are
//! Maven's version ranges.

/// What a constraint asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asks {
    /// Any version.
    Any,
    /// This requirement.
    This(String),
}

/// How a version with no operator reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Bare {
    /// That version only: Fabric.
    Exactly,
    /// That version or a later one of its major: Quilt.
    SameMajor,
}

/// The requirement of `alternatives`, one of which must hold. An alternative
/// that no loader reads never holds; none that any reads asks for nothing.
pub fn requirement<'t>(alternatives: impl IntoIterator<Item = &'t str>, bare: Bare) -> Asks {
    let mut any = Vec::new();
    for text in alternatives {
        match all(text, bare) {
            Some(Asks::Any) => return Asks::Any,
            Some(Asks::This(bounds)) => any.push(bounds),
            None => {}
        }
    }
    if any.is_empty() {
        Asks::Any
    } else {
        Asks::This(any.join(" || "))
    }
}

/// The requirement of a Maven version range, as Forge and NeoForge read one:
/// `[1.21,1.22)`, `[2.0,)`, several of them separated by commas. A version
/// with no bracket only recommends, and a range umodm does not read asks for
/// nothing.
pub fn maven(range: &str) -> Asks {
    let text: String = range.chars().filter(|c| !c.is_whitespace()).collect();
    let mut any = Vec::new();
    let mut rest = text.as_str();
    while !rest.is_empty() {
        let Some(end) = rest.find([']', ')']) else {
            return Asks::Any;
        };
        let (first, last) = (&rest[..1], &rest[end..=end]);
        if !matches!(first, "[" | "(") {
            return Asks::Any;
        }
        let inside = &rest[1..end];
        let bounds: Vec<String> = match inside.split_once(',') {
            None => vec![format!("={inside}")],
            Some((low, high)) => {
                let low = (!low.is_empty())
                    .then(|| format!("{}{low}", if first == "[" { ">=" } else { ">" }));
                let high = (!high.is_empty())
                    .then(|| format!("{}{high}", if last == "]" { "<=" } else { "<" }));
                low.into_iter().chain(high).collect()
            }
        };
        let read = |bound: &String| numbers(bound.trim_start_matches(['<', '>', '='])).is_some();
        if bounds.is_empty() || !bounds.iter().all(read) {
            return Asks::Any;
        }
        any.push(bounds.join(" "));
        rest = rest[end + 1..].trim_start_matches(',');
    }
    if any.is_empty() {
        Asks::Any
    } else {
        Asks::This(any.join(" || "))
    }
}

/// The comparisons of `text`, separated by spaces.
fn all(text: &str, bare: Bare) -> Option<Asks> {
    let mut bounds: Vec<String> = Vec::new();
    for term in text.split_whitespace() {
        bounds.extend(bound(term, bare)?);
    }
    Some(if bounds.is_empty() {
        Asks::Any
    } else {
        Asks::This(bounds.join(" "))
    })
}

/// One comparison as umodm's; none for `*`.
fn bound(term: &str, bare: Bare) -> Option<Vec<String>> {
    if matches!(term, "*" | "x" | "X") {
        return Some(Vec::new());
    }
    let (operator, version) = [">=", "<=", ">", "<", "=", "~", "^"]
        .iter()
        .find_map(|operator| Some((*operator, term.strip_prefix(operator)?)))
        .unwrap_or(("", term));
    // `1.21.x` is every version from 1.21's first preview to 1.22's.
    if let Some(stem) = [".x", ".X", ".*"]
        .iter()
        .find_map(|wild| version.strip_suffix(wild))
    {
        if !matches!(operator, "" | "=") {
            return None;
        }
        // `1.x.x` too.
        let stem = stem.trim_end_matches(['.', 'x', 'X', '*']);
        let parts = numbers(stem)?;
        return Some(vec![
            format!(">={stem}-"),
            format!("<{}-", next(&parts, parts.len() - 1)),
        ]);
    }
    let parts = numbers(version)?;
    let same = |place: usize| {
        let mut parts = parts.clone();
        parts.resize(parts.len().max(place + 1), 0);
        vec![format!(">={version}"), format!("<{}-", next(&parts, place))]
    };
    Some(match operator {
        "~" => same(1),
        "^" => same(0),
        "" if bare == Bare::SameMajor => same(0),
        "" | "=" => vec![format!("={version}")],
        operator => vec![format!("{operator}{version}")],
    })
}

/// The number after `parts` at `place`: `1.22` for `1.21.4` at 1.
fn next(parts: &[u64], place: usize) -> String {
    let mut up: Vec<String> = parts[..place].iter().map(ToString::to_string).collect();
    up.push((parts[place] + 1).to_string());
    up.join(".")
}

/// The numbers of a version both umodm and the loaders order; none for any
/// other text.
pub fn numbers(version: &str) -> Option<Vec<u64>> {
    let version = version.split('+').next()?;
    let numbers = version.split('-').next()?;
    numbers.split('.').map(|part| part.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fabric(text: &str) -> Asks {
        requirement([text], Bare::Exactly)
    }

    fn this(text: &str) -> Asks {
        Asks::This(text.to_owned())
    }

    #[test]
    fn fabric_constraints_become_comparisons() {
        for (text, asks) in [
            (">=0.16.9", ">=0.16.9"),
            (">=1.21 <1.21.2-", ">=1.21 <1.21.2-"),
            ("1.21.1", "=1.21.1"),
            ("=1.21.1", "=1.21.1"),
            ("~1.21.1", ">=1.21.1 <1.22-"),
            ("~1.21-", ">=1.21- <1.22-"),
            ("~2", ">=2 <2.1-"),
            ("^0.5.3", ">=0.5.3 <1-"),
            ("1.21.x", ">=1.21- <1.22-"),
            ("1.x", ">=1- <2-"),
            ("0.8.*", ">=0.8- <0.9-"),
            (">=0.8.1-beta.2+mc1.21", ">=0.8.1-beta.2+mc1.21"),
        ] {
            assert_eq!(fabric(text), this(asks), "{text}");
        }
        for text in ["*", "", "${loader}", ">=1.21.x"] {
            assert_eq!(fabric(text), Asks::Any, "{text:?}");
        }
    }

    #[test]
    fn alternatives_are_kept_and_any_wins() {
        let either = requirement(["0.6.x", ">=0.8"], Bare::Exactly);
        assert_eq!(either, this(">=0.6- <0.7- || >=0.8"));
        assert_eq!(requirement(["0.6.x", "*"], Bare::Exactly), Asks::Any);
        assert_eq!(requirement(["junk", "1.0"], Bare::Exactly), this("=1.0"));
    }

    #[test]
    fn maven_ranges_become_comparisons() {
        for (text, asks) in [
            ("[1.21,1.22)", ">=1.21 <1.22"),
            ("[ 2.0 , )", ">=2.0"),
            ("(,1.0]", "<=1.0"),
            ("(1.0,2.0]", ">1.0 <=2.0"),
            ("[1.21.1]", "=1.21.1"),
            ("[1,2),[3.1-beta,)", ">=1 <2 || >=3.1-beta"),
        ] {
            assert_eq!(maven(text), this(asks), "{text}");
        }
        for text in ["", "*", "1.21", "(,)", "[${version},)", "[1.0"] {
            assert_eq!(maven(text), Asks::Any, "{text:?}");
        }
    }

    #[test]
    fn a_bare_version_means_its_major_to_quilt() {
        assert_eq!(requirement(["1.2.3"], Bare::SameMajor), this(">=1.2.3 <2-"));
        assert_eq!(requirement(["=1.2.3"], Bare::SameMajor), this("=1.2.3"));
    }
}
