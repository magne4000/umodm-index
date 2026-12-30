//! Splits a script into words, numbers, texts and signs.

use super::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Word,
    Int,
    Float,
    Text,
    Name,
    StringRef,
    Sign,
    End,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: Kind,
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// A script in parts, and what it says of itself.
pub struct Source {
    pub tokens: Vec<Token>,
    /// Each comment, and where it starts.
    pub comments: Vec<(usize, String)>,
    /// Where each line starts.
    lines: Vec<usize>,
}

/// The signs of more than one character, the longest first.
const SIGNS: [&str; 20] = [
    ">>>", "==", "-=", "--", "<=", "<<", "+=", "++", "~=", "||", "^^", "@=", "/=", "*=", "**",
    "&&", "$=", "!=", ">=", "//",
];

impl Source {
    pub fn read(text: &str) -> Result<Self> {
        let mut source = Self {
            tokens: Vec::new(),
            comments: Vec::new(),
            lines: vec![0],
        };
        source.split(text)?;
        let end = text.len();
        source.tokens.push(Token {
            kind: Kind::End,
            text: String::new(),
            start: end,
            end,
        });
        Ok(source)
    }

    /// The line a place is on, from 1.
    pub fn line(&self, at: usize) -> usize {
        self.lines.partition_point(|&start| start <= at)
    }

    fn split(&mut self, text: &str) -> Result {
        let bytes = text.as_bytes();
        let mut at = 0;
        while let Some(&first) = bytes.get(at) {
            let rest = &text[at..];
            let space = rest.chars().next().filter(|c| c.is_whitespace());
            if let Some(space) = space {
                at += space.len_utf8();
                if space == '\n' {
                    self.lines.push(at);
                }
                continue;
            }
            let start = at;
            let next = bytes.get(at + 1).copied().unwrap_or(0);
            let number = |at: usize| {
                let digits = |b: &&u8| b.is_ascii_digit();
                bytes[at..].iter().take_while(digits).count()
            };
            let (kind, value) = match first {
                b'"' | b'\'' => {
                    let (value, end) = self.quoted(text, at)?;
                    at = end;
                    (
                        if first == b'"' {
                            Kind::Text
                        } else {
                            Kind::Name
                        },
                        value,
                    )
                }
                b'0'..=b'9' => {
                    let (kind, value, end) = self.number(text, at)?;
                    at = end;
                    (kind, value)
                }
                b'$' if next.is_ascii_digit()
                    || next == b'-' && bytes.get(at + 2).is_some_and(u8::is_ascii_digit) =>
                {
                    let sign = usize::from(next == b'-');
                    at += 1 + sign + number(at + 1 + sign);
                    (Kind::StringRef, text[start + 1..at].to_owned())
                }
                b'_' | b'a'..=b'z' | b'A'..=b'Z' => {
                    let part = |b: &&u8| **b == b'_' || b.is_ascii_alphanumeric();
                    loop {
                        at += bytes[at..].iter().take_while(part).count();
                        if !text[at..].starts_with("::") {
                            break;
                        }
                        at += 2;
                    }
                    (Kind::Word, text[start..at].to_owned())
                }
                _ => {
                    let long = SIGNS.iter().find(|sign| rest.starts_with(**sign));
                    if long == Some(&"//") {
                        let line = rest.split(['\r', '\n']).next().unwrap_or_default();
                        self.comments.push((start, line[2..].to_owned()));
                        at += line.len();
                        continue;
                    }
                    if long.is_none() && !b",{}[]()=-;.<+~|^@?:/*&%$#!>".contains(&first) {
                        let sign = rest.chars().next().unwrap_or_default();
                        return Err(format!(
                            "line {}: nothing starts with {sign}",
                            self.line(at)
                        ));
                    }
                    at += long.map_or(1, |sign| sign.len());
                    (Kind::Sign, text[start..at].to_owned())
                }
            };
            self.tokens.push(Token {
                kind,
                text: value,
                start,
                end: at,
            });
        }
        Ok(())
    }

    fn quoted(&mut self, text: &str, start: usize) -> Result<(String, usize)> {
        let line = self.line(start);
        let quote = text.as_bytes()[start] as char;
        let mut value = String::new();
        let mut chars = text[start + 1..].char_indices();
        while let Some((i, c)) = chars.next() {
            let at = start + 1 + i;
            match c {
                '\\' => {
                    let escaped = match chars.next().map(|(_, c)| c) {
                        Some(c) if c == '\\' || c == quote => c,
                        Some('n') if quote == '"' => '\n',
                        Some('r') if quote == '"' => '\r',
                        Some('t') if quote == '"' => '\t',
                        _ => return Err(format!("line {line}: a \\ means nothing here")),
                    };
                    value.push(escaped);
                }
                // A name with no letter is the name for none.
                c if c == quote => {
                    if quote == '\'' && value.is_empty() {
                        value.push_str("None");
                    }
                    return Ok((value, at + 1));
                }
                '\n' if quote == '\'' => {
                    return Err(format!("line {line}: a name goes over the line's end"));
                }
                _ => {
                    value.push(c);
                    if c == '\n' {
                        self.lines.push(at + 1);
                    }
                }
            }
        }
        Err(format!("line {line}: a text has no end"))
    }

    fn number(&self, text: &str, start: usize) -> Result<(Kind, String, usize)> {
        let bad = || format!("line {}: a number is badly written", self.line(start));
        let bytes = text.as_bytes();
        let peek = |at: usize| bytes.get(at).copied().unwrap_or(0);
        let digits = |at: usize| {
            at + bytes[at..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count()
        };
        let mut at = digits(start);
        let first = &text[start..at];
        if peek(at) == b'x' {
            let end = at
                + 1
                + bytes[at + 1..]
                    .iter()
                    .take_while(|b| b.is_ascii_hexdigit())
                    .count();
            if first != "0" || matches!(peek(end), b'.' | b'x') {
                return Err(bad());
            }
            let value = u32::from_str_radix(&text[at + 1..end], 16).map_err(|_| bad())?;
            return Ok((Kind::Int, (value as i32).to_string(), end));
        }
        let exponent = |c: u8| matches!(c, b'e' | b'E' | b'd' | b'D');
        if peek(at) != b'.' && !exponent(peek(at)) {
            return Ok((Kind::Int, first.to_owned(), at));
        }
        let mut second = "";
        if peek(at) == b'.' {
            let end = digits(at + 1);
            second = &text[at + 1..end];
            at = end;
        }
        let mut value = format!("{first}.{}", if second.is_empty() { "0" } else { second });
        if exponent(peek(at)) {
            let end = digits(at + 1);
            if end == at + 1 || matches!(peek(end), b'.' | b'x') {
                return Err(bad());
            }
            value.push('e');
            value.push_str(&text[at + 1..end]);
            at = end;
        } else if second.is_empty() && peek(at) != b'f' {
            return Err(bad());
        }
        Ok((Kind::Float, value, at + usize::from(peek(at) == b'f')))
    }
}
