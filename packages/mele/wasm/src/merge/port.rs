//! Carries objects from one package to another, with all they point at. It
//! resolves and names what it carries as Mod Manager does, so that a mod gets
//! the package its author saw.

use std::collections::HashMap;

use super::binary;
use super::package::{EXPORT_FORCED, Game, Import, Name, Package};
use super::props::What;
use super::types::Types;

/// The packages the game always has loaded, in the order it loads them:
/// each may point at what the ones before it hold.
pub fn loaded(game: Game) -> &'static [&'static str] {
    match game {
        Game::Le1 => &[
            "Core",
            "Engine",
            "IpDrv",
            "GFxUI",
            "PlotManagerMap",
            "SFXOnlineFoundation",
            "SFXGame",
            "SFXStrategicAI",
            "SFXGameContent_Powers",
            "PlotManager",
            "PlotManagerDLC_UNC",
            "BIOC_Materials",
            "SFXWorldResources",
            "SFXVehicleResources",
            "Startup_INT",
        ],
        Game::Le2 => &[
            "Core",
            "Engine",
            "IPDrv",
            "GFxUI",
            "WwiseAudio",
            "SFXOnlineFoundation",
            "PlotManagerMap",
            "SFXGame",
            "Startup_INT",
        ],
        Game::Le3 => &[
            "Core",
            "Engine",
            "GameFramework",
            "IPDrv",
            "GFxUI",
            "WwiseAudio",
            "SFXOnlineFoundation",
            "SFXGame",
            "Startup",
        ],
    }
}

/// Whether `to` may point at what the package `file` holds.
fn is_loaded_before(game: Game, file: &str, to: &str) -> bool {
    let before = loaded(game).iter().take_while(|&&known| known != to);
    before.into_iter().any(|&known| known == file)
}

/// Finds a class of the engine, or adds what points at it.
pub fn class_import(package: &mut Package, holder: &str, class: &str) -> i32 {
    if let Some(known) = package.find(&format!("{holder}.{class}")) {
        return known;
    }
    let holder = package.find(holder).unwrap_or_else(|| {
        let [core, of, name] =
            ["Core", "Package", holder].map(|n| package.put_name(&Name::new(n, 0)));
        package.add_import(Import {
            package: core,
            class: of,
            outer: 0,
            name,
        })
    });
    let [core, of, name] = ["Core", "Class", class].map(|n| package.put_name(&Name::new(n, 0)));
    package.add_import(Import {
        package: core,
        class: of,
        outer: holder,
        name,
    })
}

/// What one operation carries over, and where to.
pub struct Port<'a> {
    from: &'a Package,
    to: &'a mut Package,
    types: &'a Types,
    /// Each object carried or found, by its index in `from`.
    map: HashMap<i32, i32>,
    /// The exports to fill, in the order they came.
    queue: Vec<(i32, i32)>,
    /// Whether what a package that is always loaded holds is pointed at,
    /// not copied.
    global: bool,
}

impl<'a> Port<'a> {
    fn new(from: &'a Package, to: &'a mut Package, types: &'a Types, global: bool) -> Self {
        let global = global && is_loaded_before(from.game, &from.file, &to.file);
        Self {
            from,
            to,
            types,
            map: HashMap::new(),
            queue: Vec::new(),
            global,
        }
    }

    /// Gives `target` what `source` holds.
    pub fn replace(
        from: &'a Package,
        to: &'a mut Package,
        types: &'a Types,
        source: i32,
        target: i32,
    ) -> Result<(), String> {
        let mut port = Self::new(from, to, types, false);
        port.link(source, target);
        port.finish()
    }

    /// Adds `source` below `outer`, unless its path is taken. `children`:
    /// what a package holds comes along.
    pub fn add(
        from: &'a Package,
        to: &'a mut Package,
        types: &'a Types,
        source: i32,
        outer: i32,
        children: bool,
    ) -> Result<i32, String> {
        let mut port = Self::new(from, to, types, true);
        let path = port.from.path(source);
        let added = if source > 0 {
            match port.to.find(&path) {
                Some(known) => known,
                None => port.export(source, outer)?,
            }
        } else if port.from.children(source).is_empty() {
            port.import_at(source, outer)?
        } else {
            port.entry(&path)?
        };
        if children && port.from.class_name(source) == "Package" {
            port.children(source, added)?;
        }
        port.finish()?;
        Ok(added)
    }

    /// Adds a copy of `source` and of all that lies in it below `outer`.
    pub fn graft(
        from: &'a Package,
        to: &'a mut Package,
        types: &'a Types,
        source: i32,
        outer: i32,
    ) -> Result<i32, String> {
        let mut port = Self::new(from, to, types, true);
        let added = port.export(source, outer)?;
        let mut open = vec![(source, added)];
        while let Some((source, added)) = open.pop() {
            for child in from.children(source) {
                let copy = port.export(child, added)?;
                open.push((child, copy));
            }
        }
        port.finish()?;
        Ok(added)
    }

    fn children(&mut self, source: i32, added: i32) -> Result<(), String> {
        for child in self.from.children(source) {
            let path = self.from.path(child);
            let known = self.to.children(added).into_iter();
            let known = known
                .into_iter()
                .find(|&c| self.to.path(c).eq_ignore_ascii_case(&path));
            let target = match known {
                Some(known) => {
                    self.map.insert(child, known);
                    known
                }
                None if child > 0 => self.export(child, added)?,
                None => self.import_at(child, added)?,
            };
            self.children(child, target)?;
        }
        Ok(())
    }

    fn link(&mut self, source: i32, target: i32) {
        self.map.insert(source, target);
        if source > 0 && target > 0 {
            self.queue.push((source, target));
        }
    }

    /// Fills every export that came, those that come meanwhile included,
    /// then brings the shaders of their materials.
    fn finish(mut self) -> Result<(), String> {
        let mut next = 0;
        while let Some(&(source, target)) = self.queue.get(next) {
            next += 1;
            self.fill(source, target)?;
        }
        let materials: Vec<i32> = self.queue.iter().map(|&(source, _)| source).collect();
        super::shaders::copy(self.from, self.to, &materials)
    }

    fn fill(&mut self, source: i32, target: i32) -> Result<(), String> {
        let from = self.from;
        let mut data = from.data(source)?.into_owned();
        for field in binary::fields(from, self.types, source, &data)? {
            let at = field.at..field.at + 4;
            let index = i32::from_le_bytes(data[at.clone()].try_into().unwrap());
            let index = match field.what {
                What::Name => self.to.add_name(from.text(index)),
                What::Object => self.object(index)?,
                // It is set once the package is written.
                What::Offset(_) | What::Place => continue,
            };
            data[at].copy_from_slice(&index.to_le_bytes());
        }
        if from.class_name(source) == "ShaderCache" {
            // Its places count from its start from now on.
            binary::rebase(from, source, &mut data, 0)?;
        }
        self.to.set_data(target, data);
        Ok(())
    }

    /// The index in `to` of an object of `from`.
    fn object(&mut self, index: i32) -> Result<i32, String> {
        if index == 0 {
            return Ok(0);
        }
        if let Some(&known) = self.map.get(&index) {
            return Ok(known);
        }
        let from = self.from;
        let path = from.path(index);
        if index < 0 {
            if let Some(known) = self.to.find_class(&path, from.class_name(index)) {
                return Ok(known);
            }
            let found = self.entry(&path)?;
            self.map.entry(index).or_insert(found);
            return Ok(found);
        }
        let sought = if self.global {
            format!("{}.{path}", from.file)
        } else {
            path.clone()
        };
        if let Some(known) = self.existing(&sought, index) {
            return Ok(known);
        }
        if self.global {
            return self.pointer(&path);
        }
        let outer = from.outer(index);
        let outer = match self.map.get(&outer) {
            _ if outer == 0 => 0,
            Some(&known) => known,
            None => {
                let found = self.entry(&from.path(outer))?;
                let path = format!("{}.{}", self.to.path(found), from.object_name(index));
                if let Some(known) = self.existing(&path, index) {
                    return Ok(known);
                }
                found
            }
        };
        self.export(index, outer)
    }

    /// What `to` already has in the place of the export `index`: under its
    /// path, or with the name of its package before it, or without.
    fn existing(&self, path: &str, index: i32) -> Option<i32> {
        let from = self.from;
        let forced = from.is_forced(index);
        let found = self.to.find(path).or_else(|| {
            let linker = from.linker(index);
            if !forced {
                return self.to.find(&format!("{linker}.{path}"));
            }
            let inner = path.split_once('.')?.1;
            let same = from.outer(index) != 0 && linker.eq_ignore_ascii_case(&self.to.file);
            if same { self.to.find(inner) } else { None }
        })?;
        let [mine, theirs] = [from.class_name(index), self.to.class_name(found)];
        let materials = || {
            [mine, theirs]
                .iter()
                .all(|class| self.types.is_a(class, "MaterialInterface"))
        };
        (mine.eq_ignore_ascii_case(theirs) || materials()).then_some(found)
    }

    /// Finds the object at `path`, or brings it with what holds it.
    fn entry(&mut self, path: &str) -> Result<i32, String> {
        if path.is_empty() {
            return Ok(0);
        }
        if let Some(known) = self.to.find(path) {
            return Ok(known);
        }
        let (outer, _) = path.rsplit_once('.').unwrap_or_default();
        let (first, inner) = path.split_once('.').unwrap_or_default();
        if !first.is_empty()
            && first.eq_ignore_ascii_case(&self.to.file)
            && let Some(known) = self.to.find(inner)
        {
            return Ok(known);
        }
        let outer = self.entry(outer)?;
        match self.from.find(path) {
            Some(index) if index < 0 => self.import_at(index, outer),
            Some(index) => self.export(index, outer),
            None => Err(format!("{} holds no {path}", self.from.file)),
        }
    }

    fn import_at(&mut self, index: i32, outer: i32) -> Result<i32, String> {
        let import = self.from.import(index).ok_or("no such import")?;
        let [package, class, name] =
            [import.package, import.class, import.name].map(|n| self.from.name(n));
        let [package, class, name] = [package, class, name].map(|n| self.to.put_name(&n));
        let added = self.to.add_import(Import {
            package,
            class,
            outer,
            name,
        });
        self.map.insert(index, added);
        Ok(added)
    }

    /// Points at an object of a package that is always loaded.
    fn pointer(&mut self, path: &str) -> Result<i32, String> {
        let from = self.from;
        let holder = from.file.clone();
        if path.is_empty() {
            return Ok(self.to.find(&holder).unwrap_or_else(|| {
                let [core, of, name] =
                    ["Core", "Package", &holder].map(|n| self.to.put_name(&Name::new(n, 0)));
                self.to.add_import(Import {
                    package: core,
                    class: of,
                    outer: 0,
                    name,
                })
            }));
        }
        let index = from
            .find(path)
            .ok_or_else(|| format!("{holder} holds no {path}"))?;
        let named = path.contains('.')
            || path == holder
            || index < 0
            || from
                .export(index)
                .is_some_and(|e| e.export_flags & EXPORT_FORCED != 0);
        let full = if named {
            path.to_owned()
        } else {
            format!("{holder}.{path}")
        };
        if let Some(known) = self.to.find(&full) {
            return Ok(known);
        }
        let outer = match full.rsplit_once('.') {
            Some((outer, _)) if outer == holder => self.pointer("")?,
            Some((outer, _)) => self.pointer(outer)?,
            None => 0,
        };
        if index < 0 {
            return self.import_at(index, outer);
        }
        let class = from.class_name(index).to_owned();
        let root = match from.export(index).map_or(0, |e| e.class) {
            0 => "Core".to_owned(),
            class => from
                .path(class)
                .split('.')
                .next()
                .unwrap_or_default()
                .to_owned(),
        };
        let root = if matches!(&*root, "Engine" | "Core" | "SFXGame") {
            root
        } else {
            "Core".into()
        };
        let name = from.object_name(index);
        let [package, class, name] =
            [Name::new(&root, 0), Name::parse(&class), name].map(|n| self.to.put_name(&n));
        let added = self.to.add_import(Import {
            package,
            class,
            outer,
            name,
        });
        self.map.insert(index, added);
        Ok(added)
    }

    /// Adds a copy of the export `index` below `outer`, to fill later.
    fn export(&mut self, index: i32, outer: i32) -> Result<i32, String> {
        let from = self.from;
        let source = from.export(index).ok_or("no such export")?;
        let mut added = source.clone();
        // A class, a super class or an archetype is looked up by its path
        // alone.
        let mut header = |index: i32| -> Result<i32, String> {
            if index == 0 {
                return Ok(0);
            }
            let path = from.path(index);
            if index > 0 && self.global {
                return self.pointer(&path);
            }
            if index < 0 {
                return self.entry(&path);
            }
            if let Some(known) = self.to.find(&path) {
                return Ok(known);
            }
            let outer = self.entry(&from.path(from.outer(index)))?;
            self.export(index, outer)
        };
        added.class = header(source.class)?;
        added.superclass = header(source.superclass)?;
        added.archetype = header(source.archetype)?;
        added.outer = outer;
        added.name = self.to.put_name(&from.object_name(index));
        let added = self.to.add_export(added);
        // Its data is `from`'s until it is filled.
        self.to.set_data(added, Vec::new());
        self.link(index, added);
        Ok(added)
    }
}
