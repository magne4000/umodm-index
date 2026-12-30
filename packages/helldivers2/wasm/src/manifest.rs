//! `manifest.json`, as Helldivers 2 Mod Manager reads it: the folders of a mod
//! that go together, and those its user picks among.
//! <https://github.com/teutinsa/Helldivers2ModManager/tree/master/Helldivers2ModManager/Models>

use serde_json::{Map, Value};

/// What umodm reads of a `manifest.json`.
#[derive(Debug, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub parts: Parts,
}

/// Which folders a mod's files are in.
#[derive(Debug, PartialEq, Eq)]
pub enum Parts {
    /// The manifest's own.
    Whole,
    /// One of these, by its path: the first manifests had no more to say.
    One(Vec<String>),
    /// Those of each option that is on, as all are at first.
    Each(Vec<Part>),
}

/// An option, or a variant of one.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub about: String,
    pub image: Option<String>,
    /// The folders it brings.
    pub include: Vec<String>,
    /// Those one is picked of, the first unless the user says otherwise.
    pub variants: Vec<Part>,
}

impl Manifest {
    /// Reads a `manifest.json`. `None`: it is another program's, no JSON, or of a
    /// version no one described yet.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(bytes);
        let text = plain(text.strip_prefix('\u{feff}').unwrap_or(&text));
        let value: Value = serde_json::from_str(&text).ok()?;
        let fields = value.as_object()?;
        let version = field(fields, "Version").map_or(Some(0), Value::as_u64);
        let options = field(fields, "Options").and_then(Value::as_array);
        let parts = match (version, options) {
            (Some(0 | 1), None) => Parts::Whole,
            (Some(0), Some(folders)) => Parts::One(texts(folders)),
            (Some(1), Some(options)) => Parts::Each(parts(options)),
            _ => return None,
        };
        Some(Self {
            name: text_of(fields, "Name"),
            parts,
        })
    }
}

fn parts(options: &[Value]) -> Vec<Part> {
    options
        .iter()
        .filter_map(Value::as_object)
        .map(|fields| Part {
            name: text_of(fields, "Name"),
            about: text_of(fields, "Description"),
            image: Some(text_of(fields, "Image")).filter(|image| !image.is_empty()),
            include: list(fields, "Include").map_or_else(Vec::new, texts),
            variants: list(fields, "SubOptions").map_or_else(Vec::new, parts),
        })
        .collect()
}

fn texts(values: &[Value]) -> Vec<String> {
    values
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn list<'a>(fields: &'a Map<String, Value>, name: &str) -> Option<&'a [Value]> {
    field(fields, name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
}

/// The field `name`, whatever its case; none when it is null.
fn field<'a>(fields: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    fields
        .iter()
        .find(|(key, value)| key.eq_ignore_ascii_case(name) && !value.is_null())
        .map(|(_, value)| value)
}

fn text_of(fields: &Map<String, Value>, name: &str) -> String {
    field(fields, name)
        .and_then(Value::as_str)
        .map(|text| text.trim().to_owned())
        .unwrap_or_default()
}

/// `text` as JSON alone: its comments, and the commas before a closing bracket,
/// which mod managers pass over, taken out.
fn plain(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            _ if quoted => {
                kept.push(c);
                match c {
                    '\\' => kept.extend(chars.next()),
                    '"' => quoted = false,
                    _ => {}
                }
            }
            ('/', Some('/')) => while chars.next_if(|c| *c != '\n').is_some() {},
            ('/', Some('*')) => {
                let mut before = ' ';
                for c in chars.by_ref().skip(1) {
                    if before == '*' && c == '/' {
                        break;
                    }
                    before = c;
                }
            }
            (']' | '}', _) => {
                let end = kept.trim_end().len();
                if kept[..end].ends_with(',') {
                    kept.truncate(end - 1);
                }
                kept.push(c);
            }
            _ => {
                quoted = c == '"';
                kept.push(c);
            }
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_with_comments_and_spare_commas_is_read() {
        let read = Manifest::read(
            b"\xEF\xBB\xBF{ // made up\n \"Name\": \"A // \\\" b,]\", /* no\n version */ \"Options\": [\"x\", \"y\", ], }",
        );
        assert_eq!(
            read.unwrap(),
            Manifest {
                name: "A // \" b,]".into(),
                parts: Parts::One(vec!["x".into(), "y".into()]),
            }
        );
    }

    #[test]
    fn a_version_no_one_described_is_not_guessed() {
        for text in [r#"{"Version": 3, "Options": []}"#, "[]", "{"] {
            assert_eq!(Manifest::read(text.as_bytes()), None, "{text}");
        }
    }
}
