//! A text line by line, each as the pieces that count: how a modder's editor lays
//! them out is no change, nor is a comment.

/// What a text is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// WitcherScript.
    Script,
    /// XML.
    Markup,
    /// XML of the game's menus, which no mod takes anything out of: one that lacks an
    /// option is a copy of an older game's.
    Menu,
    /// Any other, such as a table.
    Plain,
}

/// What a token is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Is {
    /// A name or a number.
    Word,
    /// A quoted text.
    Text,
    /// A character by itself.
    Mark,
}

/// A piece of a line, between two of its bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub start: u32,
    pub end: u32,
    pub is: Is,
}

/// A line without what ends it; one a comment goes on after is one with those it goes
/// on in.
#[derive(Clone, Debug)]
pub struct Line<'t> {
    pub text: &'t str,
    /// Those that do something: comments are none.
    pub tokens: Vec<Token>,
}

impl<'t> Line<'t> {
    pub fn token(&self, at: usize) -> &'t str {
        let Token { start, end, .. } = self.tokens[at];
        &self.text[start as usize..end as usize]
    }

    pub fn code(&self) -> impl DoubleEndedIterator<Item = &'t str> + Clone + '_ {
        (0..self.tokens.len()).map(|at| self.token(at))
    }

    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// Whether it does nothing: blank, or comments alone.
    pub fn is_idle(&self) -> bool {
        self.tokens.is_empty()
    }

    /// What two lines that do the same have the same.
    pub fn key(&self) -> String {
        let mut key = String::with_capacity(self.text.len());
        for token in self.code() {
            key.push_str(token);
            key.push('\u{1}');
        }
        key
    }
}

/// The lines of `text`, a `kind` of text.
pub fn lines(text: &str, kind: Kind) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut rest = text;
    // What follows the last line's end is none.
    while !rest.is_empty() {
        let (line, after) = line(rest, kind);
        lines.push(line);
        rest = after;
    }
    lines
}

/// The first line of `text`, and what follows its end.
fn line(text: &str, kind: Kind) -> (Line<'_>, &str) {
    let (open, close) = match kind {
        Kind::Script => ("/*", "*/"),
        Kind::Markup | Kind::Menu => ("<!--", "-->"),
        // Which nothing in a line starts with.
        Kind::Plain => ("\n", ""),
    };
    let end_of = |at: usize| text[at..].find('\n').map(|end| at + end);
    let mut end = end_of(0).unwrap_or(text.len());
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80;
    let mut at = 0;
    while at < end {
        if bytes[at].is_ascii_whitespace() {
            at += 1;
            continue;
        }
        let rest = &text[at..];
        if rest.starts_with(open) {
            let from = at + open.len();
            at = text[from..]
                .find(close)
                .map_or(text.len(), |end| from + end + close.len());
            end = end_of(at.max(end)).unwrap_or(text.len());
            continue;
        }
        if kind == Kind::Script && rest.starts_with("//") {
            break;
        }
        let quote = bytes[at];
        let quoted = quote == b'"' || quote == b'\'' && kind == Kind::Script;
        let (to, is) = if quoted && let Some(to) = closed(&bytes[at..end], quote) {
            (at + to, Is::Text)
        } else if is_word(quote) {
            let to = bytes[at..end].iter().position(|&b| !is_word(b));
            (to.map_or(end, |to| at + to), Is::Word)
        } else {
            (at + 1, Is::Mark)
        };
        tokens.push(Token {
            start: at as u32,
            end: to as u32,
            is,
        });
        at = to;
    }
    let own = &text[..end];
    let line = Line {
        text: own.strip_suffix('\r').unwrap_or(own),
        tokens,
    };
    (line, text.get(end + 1..).unwrap_or(""))
}

/// Where the text that `quote` opens ends, past its closing one.
fn closed(text: &[u8], quote: u8) -> Option<usize> {
    let mut escaped = false;
    for (at, &b) in text.iter().enumerate().skip(1) {
        match b {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b if b == quote => return Some(at + 1),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{Kind, lines};

    fn told(text: &str, kind: Kind) -> Vec<String> {
        let lines = lines(text, kind);
        let told = lines
            .iter()
            .map(|line| line.code().collect::<Vec<_>>().join("|"));
        told.collect()
    }

    #[test]
    fn a_line_is_its_tokens() {
        assert_eq!(
            told(
                "a.b( \"x // y\", 'n m' ); // why\r\n\r\nc = 1.5f; /* one */ d",
                Kind::Script
            ),
            ["a|.|b|(|\"x // y\"|,|'n m'|)|;", "", "c|=|1|.|5f|;|d"]
        );
        assert_eq!(
            told("<a b=\"x'y\"/> <!-- it's --> d's", Kind::Markup),
            ["<|a|b|=|\"x'y\"|/|>|d|'|s"]
        );
        // One that is not closed is a mark, not the rest of the file.
        assert_eq!(told("a \" b\n\"c\"", Kind::Script), ["a|\"|b", "\"c\""]);
    }

    #[test]
    fn a_comment_goes_on_in_one_line() {
        let text = "a;\r\nb; /* one\r\n}\r\n\r\n two */ c;\r\n/* d\n*/\ne;";
        let lines = lines(text, Kind::Script);
        let own: Vec<_> = lines
            .iter()
            .map(|line| (line.text, line.tokens.len()))
            .collect();
        assert_eq!(
            own,
            [
                ("a;", 2),
                ("b; /* one\r\n}\r\n\r\n two */ c;", 4),
                ("/* d\n*/", 0),
                ("e;", 2)
            ]
        );
        assert_eq!(told("a /* b\n", Kind::Script), ["a"]);
        assert_eq!(told("a\n/*\n", Kind::Plain), ["a", "/|*"]);
    }

    #[test]
    fn blanks_and_comments_make_no_other_line() {
        let same = lines(
            "\tif(a  &&b)  // so  it is\n if ( a /**/ && b )",
            Kind::Script,
        );
        assert_eq!(same[0].key(), same[1].key());
        let other = lines("varx;\nvar x;", Kind::Script);
        assert_ne!(other[0].key(), other[1].key());
    }
}
