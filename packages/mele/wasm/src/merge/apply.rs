//! Applies a merge file's changes to one package.

use std::collections::HashMap;

use super::m3m::{AssetUpdate, Change, Merge, PropertyUpdate};
use super::package::{Name, Package};
use super::port::Port;
use super::props::{self, Value};
use super::types::Types;

pub struct Target {
    pub package: Package,
    pub types: Types,
}

impl Target {
    /// `types`: what the packages below it hold.
    pub fn new(package: Package, mut types: Types) -> Result<Self, String> {
        types.add(&package)?;
        Ok(Self { package, types })
    }

    /// Applies what `merge` changes in the package `file`.
    pub fn merge(&mut self, merge: &Merge<'_>, file: &str) -> Result<(), String> {
        if merge.game != self.package.game {
            return Err(format!("it is for {:?}, not for {:?}", merge.game, self.package.game));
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

    fn change(&mut self, merge: &Merge<'_>, change: &Change, assets: &mut HashMap<String, Package>) -> Result<(), String> {
        let mut export = self.package.find_export(&change.entry);
        if let Some(update) = &change.asset {
            export = Some(self.asset(merge, update, export, assets)?);
        }
        if change.class.is_some() {
            return Err("it adds a class".into());
        }
        let export = export.ok_or("the package holds no such object")?;
        if let Some(updates) = &change.properties {
            self.properties(export, updates)?;
        }
        if change.script.is_some() || change.members.is_some() {
            return Err("it holds a script".into());
        }
        if change.skip.is_some() {
            return Err("it skips a part of a sequence".into());
        }
        if change.disable_config {
            self.disable_config(export)?;
        }
        Ok(())
    }

    /// Replaces `export` with an object of a package the merge brings, or
    /// adds it.
    fn asset(&mut self, merge: &Merge<'_>, update: &AssetUpdate, export: Option<i32>, assets: &mut HashMap<String, Package>) -> Result<i32, String> {
        if !assets.contains_key(&update.asset) {
            let stem = update.asset.rsplit_once('.').map_or(&*update.asset, |(stem, _)| stem);
            let package = Package::read(stem, merge.asset(&update.asset)?.into())?;
            self.types.add_unknown(&package)?;
            assets.insert(update.asset.clone(), package);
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
            let mut path = update.name.split('.').map(property_name).collect::<Result<Vec<_>, _>>()?;
            let (name, index) = path.pop().ok_or("a property has no name")?;
            let value = self.value(update).map_err(|error| format!("{}: {error}", update.name))?;
            data = props::set(&mut self.package, &self.types, &data, start, &path, &name, index, &value)
                .map_err(|error| format!("{}: {error}", update.name))?;
        }
        self.package.set_data(export, data);
        Ok(())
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
                Some((name, number)) => Value::Name(Name::new(name, number.parse().map_err(|_| bad())?)),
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
            "ArrayProperty" => return Err("it is a list".into()),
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
        let flags = data.get_mut(at + 1).ok_or("it is cut short")?;
        *flags &= !0x40;
        self.package.set_data(export, data);
        Ok(())
    }
}

/// Reads `Name` or `Name[3]`.
fn property_name(text: &str) -> Result<(Name, i32), String> {
    let Some((name, index)) = text.split_once('[') else {
        return Ok((Name::parse(text), 0));
    };
    let index = index.strip_suffix(']').and_then(|index| index.parse().ok());
    Ok((Name::parse(name), index.ok_or_else(|| format!("{text} is no property"))?))
}
