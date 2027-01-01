//! Text files as the game and those who mod it write them: UTF-16 for the game up to
//! 4.04, UTF-8 for the Remastered, and whatever a modder's editor makes.

/// How a text file is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    /// UTF-8 that starts with its byte order mark.
    Utf8Marked,
    /// UTF-16, little-endian, that starts with its byte order mark.
    Utf16,
}

const UTF8_MARK: &[u8] = b"\xef\xbb\xbf";
const UTF16_MARK: &[u8] = b"\xff\xfe";

/// The text of a file, and how it is written. Bytes that are no UTF-8 are taken for
/// Western European ones, of which each is a character: only comments have some.
pub fn decode(bytes: &[u8]) -> (String, Encoding) {
    let wide = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = bytes.as_chunks::<2>().0.iter().map(|pair| unit(*pair));
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    if let Some(rest) = bytes.strip_prefix(UTF16_MARK) {
        return (wide(rest, u16::from_le_bytes), Encoding::Utf16);
    }
    if let Some(rest) = bytes.strip_prefix(b"\xfe\xff") {
        return (wide(rest, u16::from_be_bytes), Encoding::Utf16);
    }
    // Some editors leave the mark out: ASCII in UTF-16 has a zero every other byte.
    let start = &bytes[..bytes.len().min(64) & !1];
    if !start.is_empty() && { start.as_chunks::<2>().0.iter() }
        .all(|[first, second]| *first != 0 && *second == 0)
    {
        return (wide(bytes, u16::from_le_bytes), Encoding::Utf16);
    }
    let (rest, encoding) = match bytes.strip_prefix(UTF8_MARK) {
        Some(rest) => (rest, Encoding::Utf8Marked),
        None => (bytes, Encoding::Utf8),
    };
    let text = match std::str::from_utf8(rest) {
        Ok(text) => text.to_owned(),
        Err(_) => rest.iter().copied().map(char::from).collect(),
    };
    (text, encoding)
}

/// `text` as a file written in `encoding`.
pub fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Marked => [UTF8_MARK, text.as_bytes()].concat(),
        Encoding::Utf16 => {
            let mut out = UTF16_MARK.to_vec();
            out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            out
        }
    }
}

/// What ends the lines of `text`: what ends most of them.
pub fn line_end(text: &str) -> &'static str {
    let all = text.matches('\n').count();
    match 2 * text.matches("\r\n").count() > all {
        true => "\r\n",
        false => "\n",
    }
}

#[cfg(test)]
mod tests {
    use super::{Encoding, decode, encode, line_end};

    #[test]
    fn a_text_reads_however_it_is_written() {
        for encoding in [Encoding::Utf8, Encoding::Utf8Marked, Encoding::Utf16] {
            let file = encode("class Żółw {}\r\n", encoding);
            assert_eq!(decode(&file), ("class Żółw {}\r\n".to_owned(), encoding));
        }
        let unmarked: Vec<u8> = "function f() {}"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(
            decode(&unmarked),
            ("function f() {}".to_owned(), Encoding::Utf16)
        );
        let big: Vec<u8> = "\u{feff}a"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        assert_eq!(decode(&big).0, "a");
        assert_eq!(decode(b"// \xe9t\xe9").0, "// été");
        assert_eq!(decode(b""), (String::new(), Encoding::Utf8));
    }

    #[test]
    fn the_lines_end_as_most_do() {
        assert_eq!(line_end("a\r\nb\r\nc\n"), "\r\n");
        assert_eq!(line_end("a\nb\r\nc\n"), "\n");
        assert_eq!(line_end("a"), "\n");
    }
}
