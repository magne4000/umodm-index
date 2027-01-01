//! Applies a merge file's changes to one package.

use std::collections::HashMap;
use std::rc::Rc;

use super::m3m::{AssetUpdate, Change, Merge, PropertyUpdate, SequenceSkip};
use super::package::{FLAG_PUBLIC, Name, Package, Parts};
use super::port::Port;
use super::props::{self, Tag, Value};
use super::script::{self, Below, Compiler, Moved};
use super::types::{Said, Types};

pub struct Target {
    pub package: Package,
    pub types: Types,
    /// The packages loaded before it, in order.
    below: Rc<Vec<Package>>,
    /// Knows every class, once a script asks for it.
    compiler: Option<Compiler>,
    /// What those loaded before it gave every compiler so far: each of its scripts
    /// that follows an object takes a new one.
    classes: Option<Below>,
    /// What an older compiler changed.
    moved: Vec<Moved>,
}

impl Target {
    /// `below`: the packages the game loads before this one, in order.
    pub fn new(package: Package, below: Rc<Vec<Package>>) -> Result<Self, String> {
        let mut types = Types::over(below.clone());
        types.add(&package)?;
        Ok(Self {
            package,
            types,
            below,
            compiler: None,
            classes: None,
            moved: Vec::new(),
        })
    }

    fn compiler(&mut self) -> Result<Compiler, String> {
        match self.compiler.take() {
            Some(compiler) => Ok(compiler),
            None => {
                let classes = match self.classes.take() {
                    Some(classes) => classes,
                    None => Below::read(&self.below)?,
                };
                let mut compiler = Compiler::over(&classes, &self.package)?;
                self.classes = Some(classes);
                compiler.moved = std::mem::take(&mut self.moved);
                Ok(compiler)
            }
        }
    }

    /// Applies what `merge` changes in the package `file`.
    pub fn merge(&mut self, merge: &Merge<'_>, file: &str) -> Result<(), String> {
        if merge.game != self.package.game {
            return Err(format!(
                "it is for {:?}, not for {:?}",
                merge.game, self.package.game
            ));
        }
        let mut assets = HashMap::new();
        for changes in merge.files.iter().filter(|changes| changes.is_for(file)) {
            for change in &changes.changes {
                self.change(merge, change, &mut assets)
                    .map_err(|error| format!("{} in {file}: {error}", change.entry))?;
            }
        }
        Ok(())
    }

    /// The package once all is merged, and what was read of the packages below; none
    /// for all of it.
    pub fn write(mut self) -> Result<(Parts, Option<Said>), String> {
        if self.compiler.is_some() || !self.moved.is_empty() {
            let compiler = self.compiler()?;
            compiler.renumber(&mut self.package, &self.types)?;
        }
        self.types.check()?;
        // A compiler reads every class there is.
        let said = match self.classes {
            Some(_) => None,
            None => self.types.said(),
        };
        Ok((self.package.parts()?, said))
    }

    /// Puts conditions of a plot in `holder`, the class that holds the
    /// others, each a function named `F` and its number.
    pub fn plots(&mut self, holder: &str, functions: &[(String, String)]) -> Result<(), String> {
        let class = self
            .package
            .find_export(holder)
            .ok_or("it holds no conditions")?;
        let known = self.package.children(class).into_iter();
        let mut known = known.filter_map(|child| self.package.export(child));
        let public = known.any(|known| known.flags & FLAG_PUBLIC != 0);
        let mut compiler = self.compiler()?;
        let mut new = Vec::new();
        for (name, text) in functions {
            match self.package.find_export(&format!("{holder}.{name}")) {
                Some(known) => compiler
                    .function(&mut self.package, known, text)
                    .map_err(|error| format!("{name}: {error}"))?,
                None => new.push((&**name, &**text)),
            }
        }
        if !new.is_empty() {
            let names: Vec<&str> = new.iter().map(|&(name, _)| name).collect();
            compiler.members(&mut self.package, &self.below, class, new)?;
            for name in names.into_iter().filter(|_| public) {
                // As the others are.
                if let Some(index) = self.package.find_export(&format!("{holder}.{name}")) {
                    self.package.exports[index as usize - 1].flags |= FLAG_PUBLIC;
                }
            }
        }
        self.compiler = Some(compiler);
        Ok(())
    }

    fn change(
        &mut self,
        merge: &Merge<'_>,
        change: &Change,
        assets: &mut HashMap<String, Package>,
    ) -> Result<(), String> {
        let mut export = self.package.find_export(&change.entry);
        if let Some(update) = &change.asset {
            export = Some(self.asset(merge, update, export, assets)?);
        }
        if let Some(update) = &change.class {
            export = Some(self.class(&change.entry, &merge.class_text(update)?)?);
        }
        let export = export.ok_or("the package holds no such object")?;
        if let Some(updates) = &change.properties {
            self.properties(export, updates)?;
        }
        if let Some(update) = &change.script {
            let text = merge.script_text(update)?;
            let mut compiler = self.compiler()?;
            compiler.function(&mut self.package, export, &text)?;
            self.compiler = Some(compiler);
        }
        if let Some(skip) = &change.skip {
            self.skip(export, skip)?;
        }
        if let Some(update) = &change.members {
            let mut compiler = self.compiler()?;
            let texts = merge.member_texts(update)?;
            let texts = texts.iter().map(|(name, text)| (&**name, &**text));
            compiler.members(&mut self.package, &self.below, export, texts)?;
            self.compiler = Some(compiler);
            self.types.refresh(&self.package, export)?;
        }
        if change.disable_config {
            self.disable_config(export)?;
        }
        Ok(())
    }

    /// Adds a class, or replaces one a mod added before.
    fn class(&mut self, entry: &str, text: &str) -> Result<i32, String> {
        let (holder, name) = match entry.split_once('.') {
            Some((holder, name)) => (script::add_holder(&mut self.package, holder), name),
            None => (0, entry),
        };
        if name.contains('.') {
            return Err("a class lies in one package at most".into());
        }
        let known = self
            .package
            .find_class(entry, "Class")
            .filter(|&index| index > 0);
        let mut compiler = self.compiler()?;
        let index = compiler.class(&mut self.package, &self.below, holder, known, name, text)?;
        self.compiler = Some(compiler);
        self.types.refresh(&self.package, index)?;
        Ok(index)
    }

    /// Links what leads to a part of a sequence to what one of its ways out
    /// leads to.
    fn skip(&mut self, export: i32, skip: &SequenceSkip) -> Result<(), String> {
        let data = self.package.data(export)?.into_owned();
        // Another mod changed it, or did the same: Mod Manager leaves it too.
        if !format!("{:x}", md5::compute(&data)).eq_ignore_ascii_case(&skip.md5) {
            return Ok(());
        }
        let start = props::start(&self.package, export, &data, Some(&self.types))?;
        let ways = self.ways(&data, start)?;
        let way = ways
            .iter()
            .find(|way| way.name.as_deref() == Some(&*skip.link));
        let way = way.ok_or_else(|| format!("it has no way out {}", skip.link))?;
        let next: Vec<Vec<u8>> = way.links.iter().map(|(_, link)| link.clone()).collect();
        let parent = self.object(&data, start, "ParentSequence")?;
        let parent = parent.ok_or("it lies in no sequence")?;
        let holder = self.package.data(parent)?.into_owned();
        let at = props::start(&self.package, parent, &holder, Some(&self.types))?;
        let objects = self.tag(&holder, at, "SequenceObjects")?;
        let objects = objects.ok_or("its sequence holds nothing")?;
        let (objects, _) = holder[objects.value + 4..objects.end].as_chunks();
        for object in objects.iter().map(|part| i32::from_le_bytes(*part)) {
            if object <= 0 || object == export || object as usize > self.package.exports.len() {
                continue;
            }
            let data = self.package.data(object)?.into_owned();
            let start = props::start(&self.package, object, &data, Some(&self.types))?;
            let ways = self.ways(&data, start)?;
            if ways
                .iter()
                .any(|way| way.links.iter().any(|(to, _)| *to == export))
            {
                let data = self.relink(&data, start, &ways, export, &next)?;
                self.package.set_data(object, data);
            }
        }
        Ok(())
    }

    fn tag(&self, data: &[u8], start: usize, name: &str) -> Result<Option<Tag>, String> {
        let (tags, _) = props::tags(&self.package, data, start)?;
        let name = Name::parse(name);
        Ok(tags.into_iter().find(|tag| tag.name == name))
    }

    fn object(&self, data: &[u8], start: usize, name: &str) -> Result<Option<i32>, String> {
        let tag = self.tag(data, start, name)?;
        let value = tag.and_then(|tag| data.get(tag.value..tag.value + 4)?.try_into().ok());
        Ok(value.map(i32::from_le_bytes).filter(|&object| object > 0))
    }

    /// The ways out of a part of a sequence.
    fn ways(&self, data: &[u8], start: usize) -> Result<Vec<Way>, String> {
        let Some(list) = self.tag(data, start, "OutputLinks")? else {
            return Ok(Vec::new());
        };
        let mut ways = Vec::new();
        let mut at = list.value + 4;
        while at < list.end {
            let (_, end) = props::tags(&self.package, data, at)?;
            let name = self.tag(data, at, "LinkDesc")?;
            let name = name.map(|tag| super::package::Reader::new(data, tag.value).string());
            let mut way = Way {
                name: name.transpose()?,
                links: Vec::new(),
                list: None,
            };
            if let Some(links) = self.tag(data, at, "Links")? {
                let mut at = links.value + 4;
                while at < links.end {
                    let (_, end) = props::tags(&self.package, data, at)?;
                    let to = self.object(data, at, "LinkedOp")?.unwrap_or(0);
                    way.links.push((to, data[at..end].to_vec()));
                    at = end;
                }
                way.list = Some(links);
            }
            ways.push(way);
            at = end;
        }
        Ok(ways)
    }

    /// Puts the links `next` in the place of those that lead to `skipped`.
    fn relink(
        &self,
        data: &[u8],
        start: usize,
        ways: &[Way],
        skipped: i32,
        next: &[Vec<u8>],
    ) -> Result<Vec<u8>, String> {
        let list = self
            .tag(data, start, "OutputLinks")?
            .ok_or("it has no way out")?;
        let mut out = data.to_vec();
        let mut grown = 0;
        // From the last on: the places of those before stay true.
        for way in ways.iter().rev() {
            let Some(old) = &way.list else { continue };
            if !way.links.iter().any(|(to, _)| *to == skipped) {
                continue;
            }
            let kept = way
                .links
                .iter()
                .filter(|(to, _)| *to != skipped)
                .map(|(_, link)| link);
            let links: Vec<&Vec<u8>> = kept.chain(next).collect();
            let mut value = (links.len() as i32).to_le_bytes().to_vec();
            links.iter().for_each(|link| value.extend(*link));
            grown += value.len() as i32 - (old.end - old.value) as i32;
            out[old.at + 16..old.at + 20].copy_from_slice(&(value.len() as i32).to_le_bytes());
            out.splice(old.value..old.end, value);
        }
        let size = (list.end - list.value) as i32 + grown;
        out[list.at + 16..list.at + 20].copy_from_slice(&size.to_le_bytes());
        Ok(out)
    }

    /// Replaces `export` with an object of a package the merge brings, or
    /// adds it.
    fn asset(
        &mut self,
        merge: &Merge<'_>,
        update: &AssetUpdate,
        export: Option<i32>,
        assets: &mut HashMap<String, Package>,
    ) -> Result<i32, String> {
        if !assets.contains_key(&update.asset) {
            let stem = update
                .asset
                .rsplit_once('.')
                .map_or(&*update.asset, |(stem, _)| stem);
            let package = Package::read(stem, merge.asset(&update.asset)?.into())?;
            self.types.add_unknown(&package)?;
            assets.insert(update.asset.clone(), package);
        }
        // The object may be a class, or a part of one.
        if let Some(old) = self.compiler.take() {
            self.moved = old.moved;
        }
        let from = &assets[&update.asset];
        let source = from
            .find_export(&update.entry)
            .ok_or_else(|| format!("{} holds no {}", update.asset, update.entry))?;
        if let Some(target) = export {
            Port::replace(from, &mut self.package, &self.types, source, target)?;
            return Ok(target);
        }
        if !update.new {
            return Err("the package holds no such object".into());
        }
        let mut outers = Vec::new();
        let mut outer = from.outer(source);
        while outer != 0 {
            outers.push(outer);
            outer = from.outer(outer);
        }
        let mut place = 0;
        for &outer in outers.iter().rev() {
            // Mod Manager stops at the first package it finds, and puts the
            // object right there.
            if let Some(known) = self.package.find(&from.path(outer)) {
                place = known;
                break;
            }
            place = Port::add(from, &mut self.package, &self.types, outer, place, false)?;
        }
        Port::add(from, &mut self.package, &self.types, source, place, true)
    }

    fn properties(&mut self, export: i32, updates: &[PropertyUpdate]) -> Result<(), String> {
        let mut data = self.package.data(export)?.into_owned();
        let start = props::start(&self.package, export, &data, Some(&self.types))?;
        for update in updates {
            let mut path = update
                .name
                .split('.')
                .map(property_name)
                .collect::<Result<Vec<_>, _>>()?;
            let (name, index) = path.pop().ok_or("a property has no name")?;
            let value = if update.kind == "ArrayProperty" {
                self.list(export, update)
            } else {
                self.value(update)
            };
            let value = value.map_err(|error| format!("{}: {error}", update.name))?;
            data = props::set(
                &mut self.package,
                &self.types,
                &data,
                start,
                &path,
                &name,
                index,
                &value,
            )
            .map_err(|error| format!("{}: {error}", update.name))?;
        }
        self.package.set_data(export, data);
        Ok(())
    }

    /// Reads a list, which is written as a script writes it.
    fn list(&mut self, export: i32, update: &PropertyUpdate) -> Result<Value, String> {
        let text = update.value.as_deref().unwrap_or_default();
        let class = self.package.class_name(export).to_owned();
        let mut compiler = self.compiler()?;
        let written =
            compiler.property(&mut self.package, &self.below, &class, &update.name, text)?;
        self.compiler = Some(compiler);
        Ok(Value::Raw(written))
    }

    fn value(&self, update: &PropertyUpdate) -> Result<Value, String> {
        let text = update.value.as_deref().unwrap_or_default();
        let bad = || format!("{text} is no value for a {}", update.kind);
        // Mod Manager takes a comma for a thousands separator.
        let number = text.trim().replace(',', "");
        Ok(match &*update.kind {
            "FloatProperty" => Value::Float(number.parse().map_err(|_| bad())?),
            "IntProperty" => Value::Int(text.trim().parse().map_err(|_| bad())?),
            "BoolProperty" if text.trim().eq_ignore_ascii_case("true") => Value::Bool(true),
            "BoolProperty" if text.trim().eq_ignore_ascii_case("false") => Value::Bool(false),
            "NameProperty" => match text.split_once('|') {
                Some((name, number)) => {
                    Value::Name(Name::new(name, number.parse().map_err(|_| bad())?))
                }
                None => Value::Name(Name::new(text, 0)),
            },
            "ObjectProperty" => match update.value.as_deref() {
                None | Some("M3M_NULL") => Value::Object(0),
                Some(path) => {
                    let found = self.package.find(path);
                    Value::Object(found.ok_or_else(|| format!("the package holds no {path}"))?)
                }
            },
            "EnumProperty" => {
                let (of, value) = text.split_once('.').ok_or_else(bad)?;
                Value::Enum(Name::parse(of), Name::parse(value))
            }
            "StrProperty" => Value::Str(text.to_owned()),
            "StringRefProperty" => {
                let id = text.strip_prefix('$').unwrap_or(text);
                Value::StringRef(id.trim().parse().map_err(|_| bad())?)
            }
            other => return Err(format!("nothing sets a {other}")),
        })
    }

    /// Clears the flag that has the game read a variable from its settings.
    fn disable_config(&mut self, export: i32) -> Result<(), String> {
        if !self.package.class_name(export).ends_with("Property") {
            return Err("only a variable has settings to ignore".into());
        }
        let mut data = self.package.data(export)?.into_owned();
        // Its base, the next field and its size come first.
        let at = props::end(&self.package, export, &data)? + 12;
        let flags = data.get_mut(at + 1).ok_or("unexpected end of file")?;
        *flags &= !0x40;
        self.package.set_data(export, data);
        Ok(())
    }
}

/// A way out of a part of a sequence: its name, and what it leads to.
struct Way {
    name: Option<String>,
    links: Vec<(i32, Vec<u8>)>,
    list: Option<Tag>,
}

/// Reads `Name` or `Name[3]`.
fn property_name(text: &str) -> Result<(Name, i32), String> {
    let Some((name, index)) = text.split_once('[') else {
        return Ok((Name::parse(text), 0));
    };
    let index = index.strip_suffix(']').and_then(|index| index.parse().ok());
    Ok((
        Name::parse(name),
        index.ok_or_else(|| format!("{text} is no property"))?,
    ))
}
