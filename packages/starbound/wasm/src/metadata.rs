//! What a mod's `_metadata` says of it. A folder's is the game's JSON, which
//! takes comments and a string on several lines; a pack's is read by `pak`.

use serde_json::{Map, Value};

/// What umodm takes of a `_metadata`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metadata {
    /// The name other mods know it by.
    pub name: Option<String>,
    /// What it is called.
    pub title: Option<String>,
    pub version: Option<String>,
    /// A number, 0 when it gives none: the game reads the lowest first.
    pub priority: f64,
    /// The mods without which the game stops.
    pub requires: Vec<String>,
    /// The mods it loads after when they are there.
    pub includes: Vec<String>,
    /// Whether it has scripts that run as the game loads its files, which only
    /// OpenStarbound does.
    pub has_scripts: bool,
}

impl Metadata {
    pub fn of(said: &Map<String, Value>) -> Self {
        let text = |field: &str| {
            let text = said.get(field)?.as_str()?.trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        let names = |field: &str| -> Vec<String> {
            let list = said.get(field).and_then(Value::as_array);
            let names = list.into_iter().flatten().filter_map(Value::as_str);
            names.map(str::to_owned).collect()
        };
        // The game takes the name as it is, spaces around it too.
        let name = said.get("name").and_then(Value::as_str);
        Self {
            name: name.filter(|name| !name.is_empty()).map(str::to_owned),
            title: text("friendlyName").map(|text| plain(&text)),
            version: match said.get("version") {
                Some(Value::Number(number)) => Some(number.to_string()),
                _ => text("version"),
            },
            priority: said.get("priority").and_then(Value::as_f64).unwrap_or(0.0),
            requires: names("requires"),
            includes: names("includes"),
            has_scripts: said.contains_key("scripts"),
        }
    }
}

/// `text` without the game's marks for colours: `^green;Lamps^reset;`.
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('^') {
        out.push_str(before);
        let mark = after.split_once(';').filter(|(mark, _)| {
            let word = mark.trim_start_matches('#');
            !word.is_empty()
                && word
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '=' || c == ',')
        });
        match mark {
            Some((_, after)) => rest = after,
            None => {
                out.push('^');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.trim().to_owned()
}

/// The JSON object `bytes` hold, as the game reads it.
pub fn parse(bytes: &[u8]) -> Result<Map<String, Value>, String> {
    let text = String::from_utf8_lossy(bytes);
    let clean = strict(text.trim_start_matches('\u{feff}'));
    match serde_json::from_str(&clean) {
        Ok(Value::Object(said)) => Ok(said),
        Ok(_) => Err("it holds no JSON object".into()),
        Err(error) => Err(format!("it is not JSON the game can read: {error}")),
    }
}

/// `text` without its comments, and with what a string holds of several lines
/// written as JSON wants it.
fn strict(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' if in_string => {
                out.push(c);
                out.extend(chars.next());
            }
            '"' => {
                in_string = !in_string;
                out.push(c);
            }
            '\n' if in_string => out.push_str("\\n"),
            '\r' if in_string => out.push_str("\\r"),
            '\t' if in_string => out.push_str("\\t"),
            '/' if !in_string && chars.peek() == Some(&'/') => {
                while chars.next_if(|c| *c != '\n').is_some() {}
            }
            '/' if !in_string && chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                out.push(' ');
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folders_metadata_reads_as_the_game_reads_it() {
        let said = parse(
            b"\xef\xbb\xbf{\n  // a comment\n  \"name\" : \"lamps\", /* \"name\": 1 */\n  \"priority\" : -1.5,\n  \
              \"friendlyName\" : \"^green;Lamps^reset; // ^not a mark\",\n  \"version\" : 2,\n  \
              \"description\" : \"two\nlines \\\" // kept\",\n  \"includes\" : [\"a b\", 3],\n  \"link\" : \"https://x\"\n}",
        )
        .unwrap();
        assert_eq!(said["description"], "two\nlines \" // kept");
        assert_eq!(said["link"], "https://x");
        let metadata = Metadata::of(&said);
        assert_eq!(
            metadata,
            Metadata {
                name: Some("lamps".into()),
                title: Some("Lamps // ^not a mark".into()),
                version: Some("2".into()),
                priority: -1.5,
                requires: Vec::new(),
                includes: vec!["a b".into()],
                has_scripts: false,
            }
        );
        assert!(parse(b"[1]").is_err());
        assert!(parse(b"{ \"name\": }").is_err());
    }

    #[test]
    fn colours_are_no_part_of_a_name() {
        assert_eq!(plain("^#ff00aa;A^white; B"), "A B");
        assert_eq!(plain("2^3; 4"), "2 4");
        assert_eq!(plain("a ^ b"), "a ^ b");
    }
}
