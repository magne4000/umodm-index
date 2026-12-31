//! Classes, functions and the rest as a package keeps them.

use super::super::package::{Export, Game, Package, Reader, put};
use super::super::props;
use super::Result;

/// What every struct, function, state and class starts with.
#[derive(Clone, Debug, Default)]
pub struct Body {
    pub base: i32,
    pub next: i32,
    /// The first of what it holds.
    pub children: i32,
    /// How long its script is once loaded.
    pub memory: i32,
    pub script: Vec<u8>,
}

impl Body {
    fn read(r: &mut Reader<'_>) -> Result<Self> {
        let [base, next, children, memory] = [r.i32()?, r.i32()?, r.i32()?, r.i32()?];
        let size = r.count()?;
        Ok(Self {
            base,
            next,
            children,
            memory,
            script: r.take(size)?.to_vec(),
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        for part in [
            self.base,
            self.next,
            self.children,
            self.memory,
            self.script.len() as i32,
        ] {
            put(out, part);
        }
        out.extend(&self.script);
    }
}

pub type RawName = [i32; 2];

fn raw_name(r: &mut Reader<'_>) -> Result<RawName> {
    Ok([r.i32()?, r.i32()?])
}

fn put_raw(out: &mut Vec<u8>, name: RawName) {
    put(out, name[0]);
    put(out, name[1]);
}

/// The data of an export up to what its class adds.
fn head(package: &Package, index: i32, data: &[u8]) -> Result<Vec<u8>> {
    Ok(data[..props::end(package, index, data)?].to_vec())
}

#[derive(Clone, Debug, Default)]
pub struct FuncData {
    head: Vec<u8>,
    pub body: Body,
    pub native: u16,
    pub precedence: u8,
    pub flags: u32,
    pub friendly: RawName,
}

impl FuncData {
    pub fn read(package: &Package, index: i32) -> Result<Self> {
        let data = package.data(index)?;
        let head = head(package, index, &data)?;
        let mut r = Reader::new(&data, head.len());
        let body = Body::read(&mut r)?;
        let third = package.game == Game::Le3;
        Ok(Self {
            head,
            body,
            native: r.u16()?,
            precedence: if third { 0 } else { r.u8()? },
            flags: r.u32()?,
            friendly: if third { [0; 2] } else { raw_name(&mut r)? },
        })
    }

    pub fn write(&self, package: &mut Package, index: i32) {
        let mut out = self.head.clone();
        self.body.write(&mut out);
        out.extend(self.native.to_le_bytes());
        let third = package.game == Game::Le3;
        if !third {
            out.push(self.precedence);
        }
        out.extend(self.flags.to_le_bytes());
        if !third {
            put_raw(&mut out, self.friendly);
        }
        package.set_data(index, out);
    }
}

pub struct StructData {
    head: Vec<u8>,
    pub body: Body,
    pub flags: u32,
    /// The bytes of what its variables start with.
    pub defaults: Vec<u8>,
}

impl StructData {
    pub fn read(package: &Package, index: i32) -> Result<Self> {
        let data = package.data(index)?;
        let head = head(package, index, &data)?;
        let mut r = Reader::new(&data, head.len());
        let body = Body::read(&mut r)?;
        let flags = r.u32()?;
        let defaults = data[r.at..].to_vec();
        Ok(Self {
            head,
            body,
            flags,
            defaults,
        })
    }

    pub fn write(&self, package: &mut Package, index: i32) {
        let mut out = self.head.clone();
        self.body.write(&mut out);
        out.extend(self.flags.to_le_bytes());
        out.extend(&self.defaults);
        package.set_data(index, out);
    }
}

#[derive(Clone, Debug)]
pub struct StateData {
    head: Vec<u8>,
    pub body: Body,
    pub probes: u64,
    pub ignores: u64,
    pub labels: u16,
    pub flags: u32,
    /// Its functions by name.
    pub funcs: Vec<(RawName, i32)>,
}

impl StateData {
    fn parts(head: Vec<u8>, r: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            head,
            body: Body::read(r)?,
            probes: r.u64()?,
            ignores: r.u64()?,
            labels: r.u16()?,
            flags: r.u32()?,
            funcs: {
                let count = r.count()?;
                (0..count)
                    .map(|_| Ok((raw_name(r)?, r.i32()?)))
                    .collect::<Result<_>>()?
            },
        })
    }

    pub fn read(package: &Package, index: i32) -> Result<Self> {
        let data = package.data(index)?;
        let head = head(package, index, &data)?;
        let at = head.len();
        Self::parts(head, &mut Reader::new(&data, at))
    }

    fn put(&self, out: &mut Vec<u8>) {
        out.extend(&self.head);
        self.body.write(out);
        out.extend(self.probes.to_le_bytes());
        out.extend(self.ignores.to_le_bytes());
        out.extend(self.labels.to_le_bytes());
        out.extend(self.flags.to_le_bytes());
        put(out, self.funcs.len() as i32);
        for &(name, func) in &self.funcs {
            put_raw(out, name);
            put(out, func);
        }
    }

    pub fn write(&self, package: &mut Package, index: i32) {
        let mut out = Vec::new();
        self.put(&mut out);
        package.set_data(index, out);
    }
}

#[derive(Clone, Debug)]
pub struct ClassData {
    pub state: StateData,
    pub flags: u32,
    pub within: i32,
    pub config: RawName,
    pub components: Vec<(RawName, i32)>,
    /// Each with the variable that holds its table.
    pub interfaces: Vec<(i32, i32)>,
    pub library: RawName,
    pub unknown: Vec<u32>,
    pub defaults: i32,
    /// The functions looked up by number: the third game alone has them.
    pub table: Vec<i32>,
}

impl ClassData {
    pub fn read(package: &Package, index: i32) -> Result<Self> {
        let data = package.data(index)?;
        let head = data.get(..4).ok_or("unexpected end of file")?.to_vec();
        let mut r = Reader::new(&data, 4);
        let state = StateData::parts(head, &mut r)?;
        let pairs = |r: &mut Reader<'_>| -> Result<Vec<(RawName, i32)>> {
            let count = r.count()?;
            (0..count).map(|_| Ok((raw_name(r)?, r.i32()?))).collect()
        };
        Ok(Self {
            state,
            flags: r.u32()?,
            within: r.i32()?,
            config: raw_name(&mut r)?,
            components: pairs(&mut r)?,
            interfaces: {
                let count = r.count()?;
                (0..count)
                    .map(|_| Ok((r.i32()?, r.i32()?)))
                    .collect::<Result<_>>()?
            },
            library: raw_name(&mut r)?,
            unknown: {
                let count = if package.game == Game::Le2 { 2 } else { 1 };
                (0..count).map(|_| r.u32()).collect::<Result<_>>()?
            },
            defaults: r.i32()?,
            table: if package.game == Game::Le3 {
                let count = r.count()?;
                (0..count).map(|_| r.i32()).collect::<Result<_>>()?
            } else {
                Vec::new()
            },
        })
    }

    /// A class with nothing in it.
    pub fn blank(package: &mut Package) -> Self {
        let none = [package.add_name("None"), 0];
        Self {
            state: StateData {
                head: vec![0; 4],
                body: Body::default(),
                probes: 0,
                ignores: u64::MAX,
                labels: u16::MAX,
                flags: 0,
                funcs: Vec::new(),
            },
            flags: 0,
            within: 0,
            config: none,
            components: Vec::new(),
            interfaces: Vec::new(),
            library: none,
            unknown: vec![0; if package.game == Game::Le2 { 2 } else { 1 }],
            defaults: 0,
            table: Vec::new(),
        }
    }

    pub fn write(&self, package: &mut Package, index: i32) {
        let mut out = Vec::new();
        self.state.put(&mut out);
        out.extend(self.flags.to_le_bytes());
        put(&mut out, self.within);
        put_raw(&mut out, self.config);
        put(&mut out, self.components.len() as i32);
        for &(name, component) in &self.components {
            put_raw(&mut out, name);
            put(&mut out, component);
        }
        put(&mut out, self.interfaces.len() as i32);
        for &(class, table) in &self.interfaces {
            put(&mut out, class);
            put(&mut out, table);
        }
        put_raw(&mut out, self.library);
        for value in &self.unknown {
            out.extend(value.to_le_bytes());
        }
        put(&mut out, self.defaults);
        if package.game == Game::Le3 {
            put(&mut out, self.table.len() as i32);
            for &func in &self.table {
                put(&mut out, func);
            }
        }
        package.set_data(index, out);
    }
}

/// The first eight or so bytes of an object made anew: no place on the
/// network, and no property.
pub fn new_head(package: &mut Package) -> Vec<u8> {
    let mut out = vec![0; 4];
    put(&mut out, package.add_name("None"));
    put(&mut out, 0);
    out
}

/// The field that comes after another, as its data says it.
pub fn set_next(package: &mut Package, index: i32, next: i32) -> Result {
    let data = package.data(index)?;
    let at = props::end(package, index, &data)? + 4;
    if data[at..at + 4] != next.to_le_bytes() {
        let mut data = data.into_owned();
        data[at..at + 4].copy_from_slice(&next.to_le_bytes());
        package.set_data(index, data);
    }
    Ok(())
}

/// Finds an object at `path` of a class, or points at it from here. What
/// lies above it is taken for a package.
pub fn entry(package: &mut Package, path: &str, class: Option<&str>) -> i32 {
    if path.is_empty() {
        return 0;
    }
    let known = match class {
        Some(class) => package.find_class(path, class),
        None => package.find(path),
    };
    known.unwrap_or_else(|| point(package, path, class.unwrap_or("Package"), "Core"))
}

/// The same, for an object whose class lies in the package `holder`.
pub fn entry_of(package: &mut Package, path: &str, class: &str, holder: &str) -> i32 {
    match package.find_class(path, class) {
        Some(known) => known,
        None => point(package, path, class, holder),
    }
}

fn point(package: &mut Package, path: &str, class: &str, holder: &str) -> i32 {
    let (above, name) = path.rsplit_once('.').unwrap_or(("", path));
    let outer = entry(package, above, None);
    let names = [holder, class, name];
    let [package_name, class, name] =
        names.map(|n| package.put_name(&super::super::package::Name::parse(n)));
    package.add_import(super::super::package::Import {
        package: package_name,
        class,
        outer,
        name,
    })
}

/// Adds an object with no data yet.
pub fn new_export(package: &mut Package, class: i32, outer: i32, name: &str, data: Vec<u8>) -> i32 {
    let mut export = Export::new(class, 0, outer, 0, data);
    export.name = package.put_name(&super::super::package::Name::parse(name));
    package.add_export(export)
}
