//! `.m3da`: the rows a mod adds to the first game's tables, or replaces.

use std::collections::HashMap;

use serde::Deserialize;

use super::package::{Name, Package, Reader, put};
use super::props;
use super::types::Types;

/// The tables of one package of the mod that go into one of the game's.
#[derive(Deserialize)]
pub struct Part {
    /// The game's package.
    #[serde(rename = "packagefile")]
    pub into: String,
    /// The mod's.
    #[serde(rename = "mergepackagefile")]
    pub from: String,
    #[serde(rename = "mergetables")]
    pub tables: Vec<String>,
}

pub fn read(text: &str) -> Result<Vec<Part>, String> {
    serde_json::from_str(&strict(text)).map_err(|error| format!("it is invalid JSON: {error}"))
}

/// A JSON text without the comments and the commas before a closing bracket
/// that Mod Manager lets through.
pub fn strict(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.trim_start_matches('\u{feff}').chars().peekable();
    // Where the last comma went, while only blanks follow it.
    let mut comma = None;
    while let Some(c) = rest.next() {
        match c {
            '"' => {
                out.push(c);
                while let Some(c) = rest.next() {
                    out.push(c);
                    match c {
                        '\\' => out.extend(rest.next()),
                        '"' => break,
                        _ => {}
                    }
                }
                comma = None;
                continue;
            }
            '/' if rest.peek() == Some(&'/') => {
                while rest.next_if(|&c| c != '\n').is_some() {}
                continue;
            }
            '/' if rest.peek() == Some(&'*') => {
                rest.next();
                let mut last = ' ';
                for c in rest.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                continue;
            }
            ']' | '}' => {
                if let Some(at) = comma.take() {
                    out.remove(at);
                }
            }
            ',' => {
                comma = Some(out.len());
                out.push(c);
                continue;
            }
            c if !c.is_whitespace() => comma = None,
            _ => {}
        }
        out.push(c);
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
enum Cell {
    Int(i32),
    Name(Name),
    Float([u8; 4]),
}

struct Table {
    rows: Vec<String>,
    columns: Vec<Name>,
    /// Row by row; none for a cell that says nothing.
    cells: Vec<Option<Cell>>,
    /// Whether each cell is written with its place.
    placed: bool,
}

const LABELS: &str = "m_sRowLabel";
const NUMBERS: &str = "m_lstRowNumbers";

impl Table {
    fn read(package: &Package, types: &Types, index: i32) -> Result<Self, String> {
        let data = package.data(index)?;
        let start = props::start(package, index, &data, Some(types))?;
        let (tags, end) = props::tags(package, &data, start)?;
        let named = package.class_name(index) == "Bio2DA";
        let label = Name::parse(if named { LABELS } else { NUMBERS });
        let mut rows = Vec::new();
        if let Some(tag) = tags.iter().find(|tag| tag.name == label) {
            let mut r = Reader::new(&data, tag.value);
            for _ in 0..r.count()? {
                rows.push(if named {
                    package.name([r.i32()?, r.i32()?]).to_string()
                } else {
                    r.i32()?.to_string()
                });
            }
        }
        let mut r = Reader::new(&data, end);
        let first = r.i32()?;
        let placed = first == 0;
        let count = if placed { r.count()? } else { first as usize };
        let mut found = Vec::new();
        for at in 0..count {
            let at = if placed { r.count()? } else { at };
            let cell = match r.u8()? {
                0 => Cell::Int(r.i32()?),
                1 => Cell::Name(package.name([r.i32()?, r.i32()?])),
                2 => Cell::Float(r.array()?),
                other => return Err(format!("a cell is of kind {other}")),
            };
            found.push((at, cell));
        }
        if !placed {
            r.i32()?;
        }
        let columns = (0..r.count()?).map(|_| {
            let name = package.name([r.i32()?, r.i32()?]);
            r.i32()?;
            Ok(name)
        });
        let columns = columns.collect::<Result<Vec<_>, String>>()?;
        let mut cells = vec![None; rows.len() * columns.len()];
        for (at, cell) in found {
            *cells.get_mut(at).ok_or("a cell lies outside its table")? = Some(cell);
        }
        Ok(Self {
            rows,
            columns,
            cells,
            placed,
        })
    }

    fn write(&self, package: &mut Package, types: &Types, index: i32) -> Result<(), String> {
        let mut data = package.data(index)?.into_owned();
        let start = props::start(package, index, &data, Some(types))?;
        let named = package.class_name(index) == "Bio2DA";
        let name = Name::parse(if named { LABELS } else { NUMBERS });
        let mut value = Vec::new();
        put(&mut value, self.rows.len() as i32);
        for row in &self.rows {
            if named {
                for part in package.put_name(&Name::parse(row)) {
                    put(&mut value, part);
                }
            } else {
                put(
                    &mut value,
                    row.parse()
                        .map_err(|_| format!("{row} is no row's number"))?,
                );
            }
        }
        let mut raw = Vec::new();
        let kind = package.add_name("ArrayProperty");
        for part in package
            .put_name(&name)
            .into_iter()
            .chain([kind, 0, value.len() as i32, 0])
        {
            put(&mut raw, part);
        }
        raw.extend(value);
        let raw = props::Value::Raw(raw);
        data = props::set(package, types, &data, start, &[], &name, 0, &raw)?;
        let (_, end) = props::tags(package, &data, start)?;
        data.truncate(end);

        let known: Vec<(usize, &Cell)> = self
            .cells
            .iter()
            .enumerate()
            .filter_map(|(at, cell)| Some((at, cell.as_ref()?)))
            .collect();
        let placed = self.placed || known.len() < self.cells.len() || known.is_empty();
        if placed {
            put(&mut data, 0);
        }
        put(&mut data, known.len() as i32);
        for (at, cell) in known {
            if placed {
                put(&mut data, at as i32);
            }
            match cell {
                Cell::Int(value) => {
                    data.push(0);
                    put(&mut data, *value);
                }
                Cell::Name(name) => {
                    data.push(1);
                    for part in package.put_name(name) {
                        put(&mut data, part);
                    }
                }
                Cell::Float(value) => {
                    data.push(2);
                    data.extend(value);
                }
            }
        }
        if !placed {
            put(&mut data, 0);
        }
        put(&mut data, self.columns.len() as i32);
        for (at, name) in self.columns.iter().enumerate() {
            for part in package.put_name(name).into_iter().chain([at as i32]) {
                put(&mut data, part);
            }
        }
        package.set_data(index, data);
        Ok(())
    }

    /// Takes every row of `other`.
    fn take(&mut self, other: &Self) -> Result<(), String> {
        if other.rows.is_empty() {
            return Ok(());
        }
        if self.columns.is_empty() && self.rows.is_empty() {
            self.columns.clone_from(&other.columns);
        }
        if self.columns.len() != other.columns.len() {
            return Err(format!(
                "it has {} columns, and the game's has {}",
                other.columns.len(),
                self.columns.len()
            ));
        }
        let lower = |name: &Name| name.to_string().to_lowercase();
        let places: HashMap<String, usize> = self
            .columns
            .iter()
            .enumerate()
            .map(|(at, name)| (lower(name), at))
            .collect();
        let columns = other.columns.iter().map(|name| {
            let found = places.get(&lower(name)).copied();
            found.ok_or_else(|| format!("the game's has no column {name}"))
        });
        let columns = columns.collect::<Result<Vec<_>, _>>()?;
        let mut rows: HashMap<String, usize> = self
            .rows
            .iter()
            .enumerate()
            .map(|(at, name)| (name.to_lowercase(), at))
            .collect();
        let width = columns.len();
        for (name, cells) in other.rows.iter().zip(other.cells.chunks(width.max(1))) {
            let row = *rows.entry(name.to_lowercase()).or_insert(self.rows.len());
            if row == self.rows.len() {
                self.rows.push(name.clone());
                self.cells.resize(self.cells.len() + width, None);
            }
            for (cell, column) in cells.iter().zip(&columns) {
                self.cells[row * width + column].clone_from(cell);
            }
        }
        Ok(())
    }
}

/// The name of the game's table a mod's goes into: `GalaxyMap_Planet` for
/// `BIOG_2DA_GalaxyMap_X.GalaxyMap_Planet_part_7`.
pub fn table_name(path: &str) -> Result<String, String> {
    let name = Name::parse(path.rsplit('.').next().unwrap_or(path));
    let bare = Name { number: 0, ..name }.to_string();
    let bare = bare.strip_suffix("_part");
    bare.map(str::to_owned)
        .ok_or_else(|| format!("the table {path} is not named _part"))
}

/// Merges a part's tables, which lie in `from`, into the game's package.
pub fn merge(
    package: &mut Package,
    types: &Types,
    part: &Part,
    from: &Package,
) -> Result<(), String> {
    for path in &part.tables {
        let wanted = table_name(path)?.to_lowercase();
        let source = from.find_export(path);
        let source = source.ok_or_else(|| format!("{} holds no {path}", part.from))?;
        let into = (1..=package.exports.len() as i32).find(|&index| {
            let default = package
                .export(index)
                .is_some_and(|export| export.is_default());
            if default || !types.is_a(package.class_name(index), "Bio2DA") {
                return false;
            }
            let name = package.object_name(index);
            let whole = name.to_string().to_lowercase();
            let bare = Name { number: 0, ..name }.to_string().to_lowercase();
            whole == wanted || bare.starts_with(&wanted) && bare.ends_with("_part")
        });
        let into = into.ok_or_else(|| format!("{} has no table {wanted}", part.into))?;
        let mut table = Table::read(package, types, into)?;
        let rows = Table::read(from, types, source)?;
        table
            .take(&rows)
            .and_then(|()| table.write(package, types, into))
            .map_err(|error| format!("{path}: {error}"))?;
    }
    Ok(())
}
