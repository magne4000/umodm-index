//! A small, lenient XML reader and writer for LSX files.
//!
//! LSX is plain XML: `<save>`, `<version .../>`, `<region id>`, `<node id>`,
//! `<attribute id type value/>` and `<children>`. Tools write meta.lsx files
//! with raw `&`, `<` or `>` inside attribute values, which strict XML parsers
//! refuse; BG3ModManager escapes every `value="..."` before parsing them for
//! that reason (NOTES.md). This reader takes an attribute value as everything
//! up to its closing quote and decodes the entities it finds, leaving a bare
//! `&` as is. Text content is ignored: LSX keeps everything in attributes.

use crate::bg3pak::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Element {
    pub name: String,
    /// The element's XML attributes, decoded, in source order.
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
}

impl Element {
    pub fn new(name: &str, attrs: &[(&str, &str)]) -> Self {
        Element {
            name: name.to_owned(),
            attrs: attrs
                .iter()
                .map(|&(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
            children: Vec::new(),
        }
    }

    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Whether this is `<node id="{id}">`.
    pub fn is_node(&self, id: &str) -> bool {
        self.name == "node" && self.attr("id") == Some(id)
    }

    /// The `value` of the node's own `<attribute id="{id}">`, not of its
    /// children's.
    pub fn lsx_attr(&self, id: &str) -> Option<&str> {
        self.children
            .iter()
            .find(|c| c.name == "attribute" && c.attr("id") == Some(id))
            .and_then(|c| c.attr("value"))
    }

    /// The `<node>`s under the node's `<children>`.
    pub fn child_nodes(&self) -> impl Iterator<Item = &Element> {
        self.children
            .iter()
            .filter(|c| c.name == "children")
            .flat_map(|c| c.children.iter())
            .filter(|c| c.name == "node")
    }

    /// The first descendant, in document order, that `pred` accepts.
    pub fn find(&self, pred: &impl Fn(&Element) -> bool) -> Option<&Element> {
        for c in &self.children {
            if pred(c) {
                return Some(c);
            }
            if let Some(found) = c.find(pred) {
                return Some(found);
            }
        }
        None
    }

    /// Every descendant, in document order, that `pred` accepts.
    pub fn find_all<'a>(&'a self, pred: &impl Fn(&Element) -> bool, out: &mut Vec<&'a Element>) {
        for c in &self.children {
            if pred(c) {
                out.push(c);
            }
            c.find_all(pred, out);
        }
    }
}

/// Parses the document's root element.
pub(crate) fn parse(src: &str) -> Result<Element> {
    let s = src.strip_prefix('\u{feff}').unwrap_or(src);
    let b = s.as_bytes();
    let mut i = 0;
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;

    while let Some(p) = find_byte(b, i, b'<') {
        i = p;
        let rest = &s[i..];
        if rest.starts_with("<!--") {
            i = skip_past(s, i, "-->", "comment")?;
        } else if rest.starts_with("<![CDATA[") {
            i = skip_past(s, i, "]]>", "CDATA section")?;
        } else if rest.starts_with("<?") {
            i = skip_past(s, i, "?>", "processing instruction")?;
        } else if rest.starts_with("<!") {
            i = skip_past(s, i, ">", "declaration")?;
        } else if rest.starts_with("</") {
            let end = find_byte(b, i, b'>').ok_or_else(|| xml_err(i, "unclosed end tag"))?;
            let name = s[i + 2..end].trim();
            let el = stack
                .pop()
                .ok_or_else(|| xml_err(i, "end tag without a start tag"))?;
            if el.name != name {
                return Err(xml_err(i, &format!("</{name}> closes <{}>", el.name)));
            }
            attach(el, &mut stack, &mut root, i)?;
            i = end + 1;
        } else {
            let (el, closed, next) = start_tag(s, i)?;
            i = next;
            if closed {
                attach(el, &mut stack, &mut root, i)?;
            } else {
                stack.push(el);
            }
        }
    }
    if let Some(open) = stack.last() {
        return Err(Error::Xml(format!("<{}> is never closed", open.name)));
    }
    root.ok_or_else(|| Error::Xml("no root element".into()))
}

fn attach(el: Element, stack: &mut [Element], root: &mut Option<Element>, at: usize) -> Result<()> {
    match stack.last_mut() {
        Some(parent) => parent.children.push(el),
        None if root.is_none() => *root = Some(el),
        None => return Err(xml_err(at, "a second root element")),
    }
    Ok(())
}

/// Reads `<name attr="v" ...>` or `<name .../>` at `i`; returns the element,
/// whether it closed itself, and the index after the tag.
fn start_tag(s: &str, i: usize) -> Result<(Element, bool, usize)> {
    let b = s.as_bytes();
    let mut j = i + 1;
    let name_start = j;
    while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'/' && b[j] != b'>' {
        j += 1;
    }
    if j == name_start {
        return Err(xml_err(i, "a tag without a name"));
    }
    let mut el = Element {
        name: s[name_start..j].to_owned(),
        attrs: Vec::new(),
        children: Vec::new(),
    };
    loop {
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        match b.get(j) {
            None => return Err(xml_err(i, "unclosed start tag")),
            Some(b'>') => return Ok((el, false, j + 1)),
            Some(b'/') if b.get(j + 1) == Some(&b'>') => return Ok((el, true, j + 2)),
            Some(_) => {}
        }
        let key_start = j;
        while j < b.len()
            && b[j] != b'='
            && !b[j].is_ascii_whitespace()
            && b[j] != b'>'
            && b[j] != b'/'
        {
            j += 1;
        }
        let key = &s[key_start..j];
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if key.is_empty() || b.get(j) != Some(&b'=') {
            return Err(xml_err(
                j,
                &format!("attribute {key:?} of <{}> has no value", el.name),
            ));
        }
        j += 1;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        let quote = match b.get(j) {
            Some(&q @ (b'"' | b'\'')) => q,
            _ => return Err(xml_err(j, &format!("attribute {key:?} is not quoted"))),
        };
        let end =
            find_byte(b, j + 1, quote).ok_or_else(|| xml_err(j, "unclosed attribute value"))?;
        el.attrs
            .push((key.to_owned(), decode_entities(&s[j + 1..end])));
        j = end + 1;
    }
}

fn find_byte(b: &[u8], from: usize, needle: u8) -> Option<usize> {
    b.get(from..)?
        .iter()
        .position(|&c| c == needle)
        .map(|p| p + from)
}

fn skip_past(s: &str, i: usize, end: &str, what: &str) -> Result<usize> {
    s[i..]
        .find(end)
        .map(|p| i + p + end.len())
        .ok_or_else(|| xml_err(i, &format!("unclosed {what}")))
}

fn xml_err(at: usize, msg: &str) -> Error {
    Error::Xml(format!("{msg} at byte {at}"))
}

/// Decodes the five named entities and numeric references; anything else
/// after `&` is kept as written.
fn decode_entities(v: &str) -> String {
    if !v.contains('&') {
        return v.to_owned();
    }
    let mut out = String::with_capacity(v.len());
    let mut rest = v;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let decoded = rest.find(';').filter(|&e| e <= 10).and_then(|e| {
            let c = match &rest[1..e] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                n => {
                    let code = match n.strip_prefix("#x").or_else(|| n.strip_prefix("#X")) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => n.strip_prefix('#')?.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, e + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Writes a document: the XML declaration, then `root` with four-space
/// indentation, the layout of the game's own modsettings.lsx (NOTES.md).
pub(crate) fn write_document(root: &Element) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    write_element(root, 0, &mut out);
    out
}

fn write_element(el: &Element, depth: usize, out: &mut String) {
    for _ in 0..depth {
        out.push_str("    ");
    }
    out.push('<');
    out.push_str(&el.name);
    for (k, v) in &el.attrs {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        escape_into(v, out);
        out.push('"');
    }
    if el.children.is_empty() {
        out.push_str("/>\n");
        return;
    }
    out.push_str(">\n");
    for c in &el.children {
        write_element(c, depth + 1, out);
    }
    for _ in 0..depth {
        out.push_str("    ");
    }
    out.push_str("</");
    out.push_str(&el.name);
    out.push_str(">\n");
}

fn escape_into(v: &str, out: &mut String) {
    for c in v.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lenient_attribute_values() {
        let doc = "\u{feff}<?xml version=\"1.0\"?>\n<!-- c --><a x=\"1 & 2 < 3 &amp; &#x41;&#66; &bogus;\" y='q\"'><b/></a>";
        let a = parse(doc).unwrap();
        assert_eq!(a.attr("x"), Some("1 & 2 < 3 & AB &bogus;"));
        assert_eq!(a.attr("y"), Some("q\""));
        assert_eq!(a.children[0].name, "b");
    }

    #[test]
    fn refuses_broken_structure() {
        assert!(parse("<a><b></a>").is_err());
        assert!(parse("<a>").is_err());
        assert!(parse("<a/><b/>").is_err());
        assert!(parse("no xml").is_err());
        assert!(parse("<a x=1/>").is_err());
    }

    #[test]
    fn written_values_read_back() {
        let mut root = Element::new("r", &[("v", "a&b<c>\"d\"\n\te")]);
        root.children.push(Element::new("c", &[]));
        let back = parse(&write_document(&root)).unwrap();
        assert_eq!(back, root);
    }
}
