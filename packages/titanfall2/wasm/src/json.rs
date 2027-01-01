//! JSON as Northstar reads it: with comments, and a comma after the last item.

use serde_json::Value;

/// What `bytes` say; none when Northstar would not read them either.
pub fn read(bytes: &[u8]) -> Option<Value> {
    serde_json::from_str(&plain(&String::from_utf8_lossy(bytes))).ok()
}

/// `text` without its comments, and without a comma before the end of a list or of
/// an object.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // Where a comma is that may be the last of its list.
    let mut comma = None;
    while let Some(c) = rest.chars().next() {
        let length = match c {
            '"' => string(rest),
            '/' if rest.starts_with("//") => {
                rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
                continue;
            }
            '/' if rest.starts_with("/*") => {
                rest = rest[2..].split_once("*/").map_or("", |(_, rest)| rest);
                continue;
            }
            _ => c.len_utf8(),
        };
        if matches!(c, ']' | '}')
            && let Some(at) = comma
        {
            out.remove(at);
        }
        match c {
            ',' => comma = Some(out.len()),
            c if c.is_whitespace() => {}
            _ => comma = None,
        }
        out.push_str(&rest[..length]);
        rest = &rest[length..];
    }
    out
}

/// How long the string that starts `text` is, with its quotes.
fn string(text: &str) -> usize {
    let mut escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return at + 1,
            _ => {}
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::read;

    #[test]
    fn comments_and_last_commas_say_nothing() {
        let text = r#"{
            // "Name": "no",
            "Name": "A, } // \" b", /* , */
            "Scripts": [ { "Path": "a.nut", }, /* more */ ],
        }"#;
        let want = json!({ "Name": "A, } // \" b", "Scripts": [{ "Path": "a.nut" }] });
        assert_eq!(read(text.as_bytes()), Some(want));
        for bad in [
            "",
            "{ \"A\": 1 \"B\": 2 }",
            "{ \"A\": ",
            "{,}x",
            "{ \"A\": \"b }",
        ] {
            assert_eq!(read(bad.as_bytes()), None, "{bad}");
        }
    }
}
