//! `moddesc.ini`'s syntax: headers, `key = value` descriptors, and the
//! structs some values hold, `(Key=Value, Key="Quoted, value")`, alone or in
//! a list in parentheses of its own.
//! https://github.com/ME3Tweaks/ME3TweaksModManager/blob/staticfiles/documentation/datatypes.md

/// A file's headers, each with its descriptors.
pub struct Ini(Vec<(String, Vec<(String, String)>)>);

impl Ini {
    pub fn parse(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let mut headers: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if let Some(header) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                headers.push((header.trim().to_owned(), Vec::new()));
            } else if !line.starts_with(';')
                && let Some((key, value)) = line.split_once('=')
                && let Some((_, descriptors)) = headers.last_mut()
            {
                descriptors.push((key.trim().to_owned(), value.trim().to_owned()));
            }
        }
        Self(headers)
    }

    pub fn headers(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(header, _)| header.as_str())
    }

    /// A descriptor's value; none when it is missing or empty.
    pub fn get(&self, header: &str, key: &str) -> Option<&str> {
        self.0
            .iter()
            .filter(|(known, _)| known.eq_ignore_ascii_case(header))
            .flat_map(|(_, descriptors)| descriptors)
            .find(|(known, _)| known.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.as_str())
            .filter(|value| !value.is_empty())
    }

    /// A descriptor's `;`-separated list.
    pub fn list(&self, header: &str, key: &str) -> Vec<&str> {
        self.get(header, key).map(list).unwrap_or_default()
    }
}

/// The items of a `;`-separated list. A `;` in brackets separates nothing:
/// `DLC_MOD_EGM[minversion=1;…]` is one item.
pub fn list(value: &str) -> Vec<&str> {
    split(value, ';')
}

/// One struct: its keys and values, quotes taken off.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Struct(Vec<(String, String)>);

impl Struct {
    /// A key's value; none when it is missing or empty.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.as_str())
            .filter(|value| !value.is_empty())
    }

    pub fn is(&self, key: &str) -> bool {
        self.get(key)
            .is_some_and(|value| value.eq_ignore_ascii_case("true"))
    }
}

/// The structs of `value`: a list of them, or one. As Mod Manager reads it, a
/// list may lack the parentheses around it, and the commas between.
pub fn structs(value: &str) -> Result<Vec<Struct>, String> {
    let bad = || format!("{value:?} is not a list of structs");
    let value = value.trim();
    let inner = value
        .strip_prefix('(')
        .and_then(|value| value.strip_suffix(')'));
    let listed = inner
        .filter(|inner| inner.trim_start().starts_with('(') && inner.trim_end().ends_with(')'));
    let mut structs = Vec::new();
    let (mut depth, mut quoted, mut from) = (0_usize, false, 0);
    let text = listed.unwrap_or(value);
    for (index, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => {}
            '(' => {
                if depth == 0 {
                    from = index + 1;
                }
                depth += 1;
            }
            ')' => {
                depth = depth.checked_sub(1).ok_or_else(bad)?;
                if depth == 0 {
                    structs.push(one(&text[from..index]));
                }
            }
            _ => {}
        }
    }
    if structs.is_empty() || depth > 0 {
        return Err(bad());
    }
    Ok(structs)
}

fn one(text: &str) -> Struct {
    let pairs = split(text, ',').into_iter().filter_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .unwrap_or(value);
        Some((key.trim().to_owned(), value.trim().to_owned()))
    });
    Struct(pairs.collect())
}

/// `text` cut at each `at` outside quotes, parentheses and brackets, each
/// part trimmed, empty ones left out.
fn split(text: &str, at: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut quoted, mut from) = (0usize, false, 0);
    for (index, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => {}
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if c == at && depth == 0 => {
                parts.push(&text[from..index]);
                from = index + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[from..]);
    parts
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptors_belong_to_their_header() {
        let ini = Ini::parse(
            "\u{feff}[ModInfo]\r\nmodname = A = B\r\n; game = LE1\r\n[CUSTOMDLC]\nsourcedirs=X; Y;\n"
                .as_bytes(),
        );
        assert_eq!(ini.get("ModInfo", "modname"), Some("A = B"));
        assert_eq!(ini.get("ModInfo", "game"), None);
        assert_eq!(ini.list("CUSTOMDLC", "sourcedirs"), ["X", "Y"]);
    }

    #[test]
    fn structs_come_alone_or_in_a_list() {
        let one = structs("(A=1, B = \"x, (y); z\")").unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].get("b"), Some("x, (y); z"));
        let two = structs("((A=1),(A=DLC_X(0.9);DLC_Y[a=1,b=2], C=TRUE))").unwrap();
        assert_eq!(two[0].get("A"), Some("1"));
        assert_eq!(
            list(two[1].get("A").unwrap()),
            ["DLC_X(0.9)", "DLC_Y[a=1,b=2]"]
        );
        assert!(two[1].is("C"));
        for bare in ["(A=1, B=c),(A=2)", "(A=(1)) (A=2)", "((A=1)\t(A=2))"] {
            let bare = structs(bare).unwrap();
            assert_eq!((bare.len(), bare[1].get("A")), (2, Some("2")));
        }
        assert!(structs("A=1").is_err());
    }
}
