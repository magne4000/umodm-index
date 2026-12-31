//! Starbound's packs, `SBAsset6`: 8 bytes that say so, where the index starts as
//! 8 bytes big-endian, the files, then the index: `INDEX`, the pack's
//! `_metadata`, and the files' names and places. The `_metadata` is the game's
//! own binary JSON.

use serde_json::{Map, Number, Value};

const MAGIC: &[u8] = b"SBAsset6";
const INDEX: &[u8] = b"INDEX";

/// How long the header is.
const HEADER: u64 = 16;

/// How much of the index is read first; four times as much when that is short.
const FIRST: u64 = 64 << 10;

/// The bytes `length` long at `offset` of the file at a path; none while they
/// are not read yet, which asks for them.
pub type Range<'a> = dyn Fn(&str, u64, u64) -> Option<&'a [u8]> + 'a;

/// What a pack says of itself, or that it is not one of Starbound's.
#[derive(Debug, PartialEq)]
pub enum Pack {
    Says(Map<String, Value>),
    Other,
}

/// The `_metadata` of the pack at `path`, `size` bytes long; none while more of
/// it has to be read.
pub fn read(path: &str, size: u64, range: &Range<'_>) -> Result<Option<Pack>, String> {
    if size < HEADER {
        return Ok(Some(Pack::Other));
    }
    let Some(header) = range(path, 0, HEADER) else {
        return Ok(None);
    };
    let (magic, start) = header.split_at(MAGIC.len());
    if magic != MAGIC {
        return Ok(Some(Pack::Other));
    }
    let start = start.try_into().map(u64::from_be_bytes);
    let start = start.map_err(|_| format!("{path} is damaged"))?;
    let rest = size.checked_sub(start).filter(|rest| *rest > 0);
    let rest = rest.ok_or_else(|| format!("{path} is damaged: its list of files is missing"))?;
    let mut length = FIRST.min(rest);
    loop {
        let Some(index) = range(path, start, length) else {
            return Ok(None);
        };
        let mut reader = Reader(index);
        match reader.metadata() {
            Ok(said) => return Ok(Some(Pack::Says(said))),
            Err(Stop::Short) if length < rest => length = (length * 4).min(rest),
            Err(_) => {
                return Err(format!(
                    "{path} is damaged: its list of files cannot be read"
                ));
            }
        }
    }
}

enum Stop {
    /// The bytes end before the value does.
    Short,
    Damaged,
}

/// How deep a value may lie in others.
const DEPTH: usize = 64;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn metadata(&mut self) -> Result<Map<String, Value>, Stop> {
        if self.take(INDEX.len())? != INDEX {
            return Err(Stop::Damaged);
        }
        self.object(0)
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], Stop> {
        let (taken, rest) = self.0.split_at_checked(length).ok_or(Stop::Short)?;
        self.0 = rest;
        Ok(taken)
    }

    fn byte(&mut self) -> Result<u8, Stop> {
        Ok(self.take(1)?[0])
    }

    /// A number of 7 bits a byte, the highest first; every byte but the last has
    /// its top bit set.
    fn number(&mut self) -> Result<u64, Stop> {
        let mut number: u64 = 0;
        loop {
            let byte = self.byte()?;
            let shifted = number.checked_mul(128).ok_or(Stop::Damaged)?;
            number = shifted | u64::from(byte & 127);
            if byte & 128 == 0 {
                return Ok(number);
            }
        }
    }

    fn count(&mut self) -> Result<usize, Stop> {
        self.number()?.try_into().map_err(|_| Stop::Damaged)
    }

    fn text(&mut self) -> Result<String, Stop> {
        let length = self.count()?;
        Ok(String::from_utf8_lossy(self.take(length)?).into_owned())
    }

    fn object(&mut self, depth: usize) -> Result<Map<String, Value>, Stop> {
        (0..self.count()?)
            .map(|_| Ok((self.text()?, self.value(depth)?)))
            .collect()
    }

    fn value(&mut self, depth: usize) -> Result<Value, Stop> {
        if depth > DEPTH {
            return Err(Stop::Damaged);
        }
        Ok(match self.byte()? {
            1 => Value::Null,
            2 => {
                let bytes = self.take(8)?.try_into().map_err(|_| Stop::Damaged)?;
                Number::from_f64(f64::from_be_bytes(bytes)).map_or(Value::Null, Value::Number)
            }
            3 => Value::Bool(self.byte()? != 0),
            4 => {
                // The sign is the lowest bit.
                let number = self.number()?;
                let half = i64::try_from(number >> 1).map_err(|_| Stop::Damaged)?;
                Value::from(if number & 1 == 1 { -half - 1 } else { half })
            }
            5 => Value::String(self.text()?),
            6 => (0..self.count()?)
                .map(|_| self.value(depth + 1))
                .collect::<Result<Value, Stop>>()?,
            7 => Value::Object(self.object(depth + 1)?),
            _ => return Err(Stop::Damaged),
        })
    }
}

/// A made-up pack that says `metadata` and holds `files`, for the tests.
#[cfg(test)]
pub fn packed(metadata: &Value, files: &[(&str, &[u8])]) -> Vec<u8> {
    fn number(out: &mut Vec<u8>, number: u64) {
        let mut bytes = vec![(number & 127) as u8];
        let mut rest = number >> 7;
        while rest > 0 {
            bytes.push((rest & 127) as u8 | 128);
            rest >>= 7;
        }
        out.extend(bytes.iter().rev());
    }
    fn text(out: &mut Vec<u8>, text: &str) {
        number(out, text.len() as u64);
        out.extend(text.as_bytes());
    }
    fn object(out: &mut Vec<u8>, object: &Map<String, Value>) {
        number(out, object.len() as u64);
        for (key, value) in object {
            text(out, key);
            put(out, value);
        }
    }
    fn put(out: &mut Vec<u8>, value: &Value) {
        match value {
            Value::Null => out.push(1),
            Value::Bool(yes) => out.extend([3, u8::from(*yes)]),
            Value::Number(it) => match it.as_i64() {
                Some(it) => {
                    out.push(4);
                    let half = if it < 0 { -(it + 1) } else { it } as u64;
                    number(out, half << 1 | u64::from(it < 0));
                }
                None => {
                    out.push(2);
                    out.extend(it.as_f64().unwrap().to_be_bytes());
                }
            },
            Value::String(it) => {
                out.push(5);
                text(out, it);
            }
            Value::Array(list) => {
                out.push(6);
                number(out, list.len() as u64);
                list.iter().for_each(|value| put(out, value));
            }
            Value::Object(it) => {
                out.push(7);
                object(out, it);
            }
        }
    }
    let mut out = [MAGIC, &[0; 8]].concat();
    let mut places = Vec::new();
    for (path, bytes) in files {
        places.push((path, out.len() as u64, bytes.len() as u64));
        out.extend(*bytes);
    }
    let start = out.len() as u64;
    out[MAGIC.len()..HEADER as usize].copy_from_slice(&start.to_be_bytes());
    out.extend(INDEX);
    object(&mut out, metadata.as_object().unwrap());
    number(&mut out, places.len() as u64);
    for (path, offset, length) in places {
        text(&mut out, path);
        out.extend(offset.to_be_bytes());
        out.extend(length.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use serde_json::json;

    use super::*;

    /// Reads `pack` as umodm would, and counts the bytes asked for.
    fn whole(pack: &[u8]) -> (Result<Option<Pack>, String>, u64) {
        let asked = RefCell::new(0);
        let range = |_: &str, offset: u64, length: u64| {
            *asked.borrow_mut() += length;
            pack.get(offset as usize..(offset + length) as usize)
        };
        let read = read("a.pak", pack.len() as u64, &range);
        (read, asked.into_inner())
    }

    #[test]
    fn a_pack_says_what_it_was_packed_with() {
        let metadata = json!({
            "name": "FrackinUniverse", "priority": -9999, "half": -0.5, "big": 300,
            "requires": [], "includes": ["Caf\u{e9}", "b"], "scripts": { "onLoad": [null, true] },
        });
        let pack = packed(
            &metadata,
            &[("/a.config", b"{}"), ("/big.png", &[0; 100_000])],
        );
        let (read, asked) = whole(&pack);
        assert_eq!(
            read,
            Ok(Some(Pack::Says(metadata.as_object().unwrap().clone())))
        );
        assert!(asked < 1000, "{asked}");
    }

    #[test]
    fn a_long_index_is_read_as_far_as_its_metadata() {
        let long = json!({ "description": "x".repeat(200_000), "name": "after" });
        let files: Vec<(String, &[u8])> =
            (0..200_000).map(|n| (format!("/{n}"), &b""[..])).collect();
        let files: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(path, it)| (path.as_str(), *it))
            .collect();
        let pack = packed(&long, &files);
        let (read, asked) = whole(&pack);
        let Ok(Some(Pack::Says(said))) = read else {
            panic!("{read:?}")
        };
        assert_eq!(said["name"], "after");
        assert!(
            asked < 400_000 && pack.len() > 4_000_000,
            "{asked} of {}",
            pack.len()
        );
    }

    #[test]
    fn another_games_pack_and_a_cut_one_are_told() {
        assert_eq!(whole(b"PAK").0, Ok(Some(Pack::Other)));
        assert_eq!(whole(&[7; 64]).0, Ok(Some(Pack::Other)));
        let pack = packed(&json!({ "name": "cut" }), &[("/a", b"a")]);
        assert!(whole(&pack[..20]).0.is_err());
        assert!(whole(&pack[..pack.len() - 30]).0.is_err());
        let mut bad = pack.clone();
        bad[17] = b'?';
        assert!(whole(&bad).0.is_err());
    }
}
