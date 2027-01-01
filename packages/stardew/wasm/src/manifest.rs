//! `manifest.json`, as SMAPI reads it
//! (<https://stardewvalleywiki.com/Modding:Modder_Guide/APIs/Manifest>): JSON
//! with comments and trailing commas, whose field names have any case.

use serde_json::{Map, Value};

/// What a `manifest.json` says that matters to a manager.
#[derive(Debug)]
pub struct Manifest {
    /// Its name for people.
    pub name: String,
    /// Its permanent id, in lowercase: SMAPI compares ids in any case.
    pub id: String,
    /// The same as its author writes it.
    pub written: String,
    /// Its version, when it is one umodm reads.
    pub version: Option<String>,
    /// The mods it does not load without.
    pub needs: Vec<Need>,
    /// The number of its page on Nexus Mods.
    pub nexus: Option<u32>,
    /// The oldest version of the game it loads in.
    pub game: Option<String>,
}

/// A mod another needs.
#[derive(Debug, PartialEq, Eq)]
pub struct Need {
    /// Its id, in lowercase.
    pub id: String,
    /// The oldest version that will do.
    pub at_least: Option<String>,
}

impl Manifest {
    /// Reads the bytes of a `manifest.json`.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let text = String::from_utf8_lossy(bytes);
        let json: Value = serde_json::from_str(&strict(text.trim_start_matches('\u{feff}')))
            .map_err(|e| format!("invalid JSON: {e}"))?;
        let fields = json.as_object().ok_or("it is not a JSON object")?;
        let written = text_of(fields, "UniqueID").ok_or("UniqueID is missing")?;
        let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
        if !written.chars().all(safe) {
            return Err(format!(
                "the UniqueID {written:?} is invalid. Only letters, digits, `.`, `_` and `-` are \
                 allowed"
            ));
        }
        let mut needs: Vec<Need> = Vec::new();
        let pack_for = field(fields, "ContentPackFor").and_then(Value::as_object);
        let others = field(fields, "Dependencies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .filter(|other| {
                !field(other, "IsRequired").is_some_and(|required| match required {
                    Value::Bool(required) => !required,
                    Value::String(text) => text.trim().eq_ignore_ascii_case("false"),
                    _ => false,
                })
            });
        for other in pack_for.into_iter().chain(others) {
            let Some(id) = text_of(other, "UniqueID") else {
                continue;
            };
            let need = Need {
                id: id.to_lowercase(),
                at_least: field(other, "MinimumVersion").and_then(version),
            };
            match needs.iter_mut().find(|known| known.id == need.id) {
                // Said twice: what it packs for, and among the others.
                Some(known) if known.at_least.is_none() => known.at_least = need.at_least,
                Some(_) => {}
                None => needs.push(need),
            }
        }
        let nexus = field(fields, "UpdateKeys")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find_map(nexus_page);
        Ok(Self {
            name: text_of(fields, "Name").unwrap_or(written).to_owned(),
            id: written.to_lowercase(),
            written: written.to_owned(),
            version: field(fields, "Version").and_then(version),
            needs,
            nexus,
            game: field(fields, "MinimumGameVersion").and_then(version),
        })
    }
}

/// The name and the version by which SMAPI's log speaks of the mod whose
/// `manifest.json` holds `bytes`.
pub fn called(bytes: &[u8]) -> Option<(String, Option<String>)> {
    let text = String::from_utf8_lossy(bytes);
    let json: Value = serde_json::from_str(&strict(text.trim_start_matches('\u{feff}'))).ok()?;
    let fields = json.as_object()?;
    let name = text_of(fields, "Name")?.to_owned();
    Some((name, text_of(fields, "Version").map(str::to_owned)))
}

/// The field `name`, whatever its case.
fn field<'a>(fields: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    fields.get(name).or_else(|| {
        fields
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    })
}

/// The text the field `name` holds, unless it is blank.
fn text_of<'a>(fields: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    field(fields, name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// A version as umodm writes one: dotted numbers, then maybe `-` and a
/// pre-release, then maybe `+` and build text. Old manifests spell it as an
/// object.
fn version(value: &Value) -> Option<String> {
    if let Some(parts) = value.as_object() {
        let number = |name| field(parts, name).map_or(Some(0), Value::as_u64);
        let mut text = format!(
            "{}.{}.{}",
            number("MajorVersion")?,
            number("MinorVersion")?,
            number("PatchVersion")?
        );
        if let Some(build) = text_of(parts, "Build").filter(|build| *build != "0") {
            text = format!("{text}-{build}");
        }
        return version(&Value::String(text));
    }
    let text = value.as_str()?.trim();
    let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
    let end = text.find(['-', '+']).unwrap_or(text.len());
    let (numbers, rest) = text.split_at(end);
    let dotted = numbers
        .split('.')
        .all(|part| (1..=9).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()));
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+');
    (dotted && rest.len() != 1 && rest.chars().all(plain)).then(|| text.to_owned())
}

/// The page an update key names: `Nexus:2400`, `Nexus:2400@part`.
fn nexus_page(key: &str) -> Option<u32> {
    let (site, page) = key.split_once(':')?;
    let page = page.split('@').next().unwrap_or(page).trim();
    let number = page.parse().ok().filter(|number| *number > 0)?;
    site.trim().eq_ignore_ascii_case("nexus").then_some(number)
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

    fn need(id: &str, at_least: Option<&str>) -> Need {
        Need {
            id: id.into(),
            at_least: at_least.map(str::to_owned),
        }
    }

    #[test]
    fn a_manifest_is_read_as_smapi_reads_it() {
        let text = "\u{feff}{
            // What people see
            \"Name\": \"East \\\"//Scarp\\\"\", /* the
            author */ \"author\": \"Lemurkat\",
            \"Version\": \"2.4.0-beta.1\",
            \"uniqueid\": \"Lemurkat.EastScarp\",
            \"MinimumGameVersion\": \"1.6.9\",
            \"ContentPackFor\": { \"UniqueID\": \"Pathoschild.ContentPatcher\", },
            \"Dependencies\": [
                { \"UniqueID\": \"spacechase0.SpaceCore\", \"MinimumVersion\": \"1.20\" },
                { \"UniqueID\": \"pathoschild.contentpatcher\", \"MinimumVersion\": \"2.0.0\" },
                { \"UniqueID\": \"some.Extra\", \"IsRequired\": false, },
                { \"UniqueID\": \"\" },
            ],
            \"UpdateKeys\": [ \"GitHub:a/b\", \"Nexus: 5787@main\" ],
        }";
        let read = Manifest::read(text.as_bytes()).unwrap();
        assert_eq!(read.name, "East \"//Scarp\"");
        assert_eq!(read.id, "lemurkat.eastscarp");
        assert_eq!(read.version.as_deref(), Some("2.4.0-beta.1"));
        assert_eq!(read.game.as_deref(), Some("1.6.9"));
        assert_eq!(read.nexus, Some(5787));
        assert_eq!(
            read.needs,
            [
                need("pathoschild.contentpatcher", Some("2.0.0")),
                need("spacechase0.spacecore", Some("1.20")),
            ]
        );
    }

    #[test]
    fn versions_are_those_umodm_reads() {
        let old = serde_json::json!({"MajorVersion": 1, "MinorVersion": 2, "Build": "beta"});
        assert_eq!(version(&old).as_deref(), Some("1.2.0-beta"));
        for (text, read) in [
            ("1.0", Some("1.0")),
            ("v1.2.3+mc", Some("1.2.3+mc")),
            ("%ProjectVersion%", None),
            ("1..2", None),
            ("1.0-", None),
            ("", None),
        ] {
            assert_eq!(version(&Value::from(text)).as_deref(), read, "{text}");
        }
    }

    #[test]
    fn what_smapi_refuses_is_refused() {
        for (text, why) in [
            ("{ \"Name\": \"x\" }", "UniqueID is missing"),
            ("{ \"UniqueID\": \"a b\" }", "\"a b\" is invalid"),
            ("[]", "not a JSON object"),
            ("{ \"UniqueID\": \"a\" ", "invalid JSON"),
        ] {
            let error = Manifest::read(text.as_bytes()).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
    }
}
