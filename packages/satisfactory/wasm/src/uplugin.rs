//! A plugin's `.uplugin`, as Unreal Engine and SML read it: JSON with comments
//! and trailing commas, whose field names have any case.

use serde_json::{Map, Value};

/// What umodm takes of a `.uplugin`.
#[derive(Debug, Default, PartialEq)]
pub struct Uplugin {
    /// What it is called.
    pub title: Option<String>,
    /// Its version as written, which umodm may not read.
    pub version: Option<String>,
    /// The builds of the game it runs on, as a range.
    pub game: Option<String>,
    /// Whether it goes in the `GameFeatures` folder.
    pub is_feature: bool,
    /// The mods it names.
    pub mods: Vec<Asked>,
}

/// A mod another names.
#[derive(Debug, PartialEq)]
pub struct Asked {
    pub name: String,
    /// The versions that will do, as a range.
    pub range: String,
    /// Whether the plugin does without it.
    pub is_optional: bool,
}

impl Uplugin {
    /// Reads the bytes of a `.uplugin`.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let said: Value = serde_json::from_str(&strict(&decoded(bytes)))
            .map_err(|error| format!("invalid JSON: {error}"))?;
        let said = said.as_object().ok_or("not a JSON object")?;
        let others = field(said, "Plugins").and_then(Value::as_array);
        let others = others.into_iter().flatten().filter_map(Value::as_object);
        let mods = others.filter_map(|other| {
            // One without a range may be the engine's own, which no name tells.
            let range = field(other, "SemVersion")?.as_str()?;
            let named = !is(other, "BasePlugin", false) && is(other, "Enabled", true);
            named.then_some(Asked {
                name: text(other, "Name")?,
                range: range.trim().to_owned(),
                is_optional: is(other, "Optional", false),
            })
        });
        Ok(Self {
            title: text(said, "FriendlyName"),
            // SML falls back on Unreal Engine's own, and never on `VersionName`.
            version: ["SemVersion", "Version"]
                .iter()
                .find_map(|name| text(said, name)),
            game: text(said, "GameVersion"),
            is_feature: is(said, "GameFeature", false),
            mods: mods.collect(),
        })
    }
}

/// The field `name`, whatever its case.
fn field<'a>(said: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    said.get(name).or_else(|| {
        said.iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    })
}

/// The text or the number the field `name` holds, unless it is blank.
fn text(said: &Map<String, Value>, name: &str) -> Option<String> {
    match field(said, name)? {
        Value::String(text) => Some(text.trim().to_owned()).filter(|text| !text.is_empty()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// Whether the field `name` says yes; `default` when it says neither.
fn is(said: &Map<String, Value>, name: &str, default: bool) -> bool {
    match field(said, name) {
        Some(Value::Bool(yes)) => *yes,
        Some(Value::String(text)) => text.trim().eq_ignore_ascii_case("true"),
        _ => default,
    }
}

/// The text `bytes` hold: Unreal Engine writes UTF-16 where a letter is not ASCII.
fn decoded(bytes: &[u8]) -> String {
    let wide = |unit: fn([u8; 2]) -> u16| {
        let (pairs, _) = bytes[2..].as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().copied().map(unit).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// `text` without its comments and trailing commas.
fn strict(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = rest.next() {
        if quoted {
            out.push(c);
            match c {
                '\\' => out.extend(rest.next()),
                '"' => quoted = false,
                _ => {}
            }
            continue;
        }
        match (c, rest.peek()) {
            ('"', _) => {
                quoted = true;
                out.push(c);
            }
            ('/', Some('/')) => while rest.next_if(|c| *c != '\n').is_some() {},
            ('/', Some('*')) => {
                rest.next();
                let mut last = ' ';
                for c in rest.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                out.push(' ');
            }
            (']' | '}', _) => {
                let kept = out.trim_end().len();
                if out[..kept].ends_with(',') {
                    out.truncate(kept - 1);
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uplugin_reads_as_the_engine_reads_it() {
        let text = "{
            // What people see
            \"FriendlyName\": \"Lamps, \\\"//big\\\" ,]\", /* \"FriendlyName\":
            1, */ \"Version\": 3,
            \"semversion\": \" 3.1.0 \",
            \"GameVersion\": \">=520140\",
            \"GameFeature\": true,
            \"Plugins\": [
                { \"Name\": \"SML\", \"SemVersion\": \"^3.12.0\", \"Enabled\": true, },
                { \"Name\": \"Paint\", \"SemVersion\": \"\", \"Optional\": true },
                { \"Name\": \"EnhancedInput\", \"SemVersion\": \"*\", \"BasePlugin\": true },
                { \"Name\": \"Niagara\", \"Enabled\": true },
                { \"Name\": \"Off\", \"SemVersion\": \"*\", \"Enabled\": false },
                { \"SemVersion\": \"*\" }, // no name
            ],
        }";
        let asked = |name: &str, range: &str, is_optional| Asked {
            name: name.into(),
            range: range.into(),
            is_optional,
        };
        let expected = Uplugin {
            title: Some("Lamps, \"//big\" ,]".into()),
            version: Some("3.1.0".into()),
            game: Some(">=520140".into()),
            is_feature: true,
            mods: vec![asked("SML", "^3.12.0", false), asked("Paint", "", true)],
        };
        let marked = |mark: &[u8], text: Vec<u8>| [mark, &text].concat();
        let wide = |bytes: fn(u16) -> [u8; 2]| text.encode_utf16().flat_map(bytes).collect();
        for bytes in [
            text.as_bytes().to_vec(),
            marked(b"\xef\xbb\xbf", text.into()),
            marked(b"\xff\xfe", wide(u16::to_le_bytes)),
            marked(b"\xfe\xff", wide(u16::to_be_bytes)),
        ] {
            assert_eq!(Uplugin::read(&bytes).as_ref(), Ok(&expected));
        }
    }

    #[test]
    fn a_version_is_the_first_field_that_has_one() {
        let version = |text: &str| Uplugin::read(text.as_bytes()).unwrap().version;
        assert_eq!(
            version("{ \"SemVersion\": \"\", \"VersionName\": \"1.2\", \"Version\": 3 }"),
            Some("3".into())
        );
        assert_eq!(version("{ \"VersionName\": \"1.2\" }"), None);
        assert_eq!(version("{}"), None);
    }

    #[test]
    fn what_is_not_json_says_so() {
        for (text, why) in [("{ \"Version\": ", "invalid JSON"), ("[]", "not a JSON")] {
            let error = Uplugin::read(text.as_bytes()).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
    }
}
