//! The `mod_info` format: a Project Zomboid mod, compiled to the Mod JSON umodm
//! reads (SPEC §12 `[[mod]]`).
//!
//! A mod lands in the user's `mods/`, in a folder named by its id. A Workshop item
//! may hold several: those that exclude each other are one choice, and every other is
//! one to leave out, in an order where a mod comes after those of the item it needs.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::layout::{self, Contained, Fit};
use crate::version::Version;

/// The metadata the game file reads, by the member path of each `mod.info` and each
/// map's `map.info`.
mod field {
    /// The id of a mod the game loads.
    pub const MOD_ID: &str = "ModId";
    /// The versions of the game a mod is for, when the installation's is none.
    pub const MADE_FOR: &str = "MadeFor";
    /// The folder of a map, which a server lists.
    pub const MAP: &str = "Map";
}

/// The map every server has, last in its list: a mod that changes it adds none.
const OWN_MAP: &str = "Muldraugh, KY";

/// Files that are the mod's author's, not the mod's.
const LEFT_OUT: [&str; 6] = [".git", ".github", ".vs", ".vscode", ".idea", "__MACOSX"];

/// The value of a choice with none of its mods.
const NONE: &str = "none";

/// Compiles the artifact whose files are `paths`, for the version `game` when an
/// installation told it. `None`: no mod, or an installer, which umodm reads itself.
pub fn compile<'b>(
    paths: &[&str],
    bytes: &dyn Fn(&str) -> Option<&'b [u8]>,
    game: Option<Version>,
) -> Result<Option<Value>, String> {
    let installer = |path: &&str| path.to_lowercase().ends_with("fomod/moduleconfig.xml");
    if paths.iter().any(installer) {
        return Ok(None);
    }
    let paths: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|path| !is_left_out(path))
        .collect();
    let roots = layout::roots(&paths);
    let mods: Result<Vec<Contained<'_>>, String> = roots
        .iter()
        .map(|root| layout::read(root, &paths, bytes, game))
        .collect();
    let item = Item::of(mods?);
    let Some(first) = item.mods.first() else {
        return Ok(None);
    };

    let alone = item.mods.len() == 1;
    let name = if alone { first.info.name.as_str() } else { "" };
    let mut out = Map::new();
    out.insert("id".into(), json!(slug(name)));
    out.insert("name".into(), json!(name));
    let on = item.on();
    let order = item.order();
    let (files, asked) = match alone {
        true => (placed(&paths, first), Choices::default()),
        false => (Vec::new(), item.choices(&paths, &on, &order)),
    };
    out.insert("files".into(), Value::Array(files));

    let mut provides: Vec<String> = Vec::new();
    let mut depends = Vec::new();
    let mut conflicts = Vec::new();
    let (mut after, mut before) = (Vec::new(), Vec::new());
    let mut titles: BTreeMap<String, &str> = BTreeMap::new();
    let mut metadata = Map::new();
    let mut notes = Vec::new();
    for &at in &order {
        let Contained { info, .. } = &item.mods[at];
        let id = called(&info.id);
        if !provides.iter().any(|known| name_of(known) == id) {
            provides.push(match &info.version {
                Some(version) => format!("{id}@{version}"),
                None => id.clone(),
            });
        }
        for old in &info.renamed_from {
            let old = called(old);
            if !provides.iter().any(|known| name_of(known) == old) {
                provides.push(old);
            }
        }
        if info.title() != id {
            titles.insert(id.clone(), info.title());
        }
        // Two copies of one mod never load together.
        if on[at] {
            push(&mut conflicts, id);
        }
    }
    for &at in &order {
        let Contained {
            info, file, fit, ..
        } = &item.mods[at];
        let outside = |ids: &'_ [String], list: &mut Vec<String>| {
            for id in ids.iter().filter(|id| !item.has(id)) {
                push(list, called(id));
            }
        };
        if on[at] {
            outside(&info.requires, &mut depends);
            outside(&info.incompatible, &mut conflicts);
        }
        outside(&info.after, &mut after);
        outside(&info.before, &mut before);
        let lists = [&info.requires, &info.incompatible];
        for id in lists.into_iter().flatten().filter(|id| called(id) != **id) {
            titles.entry(called(id)).or_insert(id);
        }

        let mut fields = Map::new();
        match fit {
            Fit::Loads => drop(fields.insert(field::MOD_ID.into(), json!(info.id))),
            Fit::MadeFor(versions) => {
                fields.insert(field::MADE_FOR.into(), json!(versions));
            }
            Fit::Broken(line) => notes.push(format!(
                "{} does not load in the game. Its mod.info says \"{line}\", and the game \
                 reads only versions such as 42.0",
                info.title()
            )),
        }
        metadata.insert((*file).to_owned(), Value::Object(fields));
        if *fit == Fit::Loads {
            let maps = paths
                .iter()
                .filter_map(|path| Some((*path, map_of(path, &item.mods[at].read)?)));
            for (path, map) in maps {
                metadata.insert(path.to_owned(), json!({ field::MAP: map }));
            }
        }
    }
    notes.extend(outside_note(&paths, &roots));

    out.insert("provides".into(), json!(provides));
    out.insert("depends".into(), json!(depends));
    out.insert("conflicts".into(), json!(conflicts));
    out.insert("load_after".into(), json!(after));
    out.insert("load_before".into(), json!(before));
    if !titles.is_empty() {
        out.insert("titles".into(), json!(titles));
    }
    out.insert("notes".into(), json!(notes));
    metadata.retain(|_, fields| fields.as_object().is_some_and(|fields| !fields.is_empty()));
    out.insert("metadata".into(), Value::Object(metadata));
    out.insert("choice".into(), Value::Array(asked.choices));
    out.insert("fact".into(), Value::Array(asked.facts));
    out.insert("option".into(), Value::Array(asked.options));
    out.retain(|key, value| {
        matches!(key.as_str(), "id" | "name" | "files")
            || value.as_array().is_none_or(|list| !list.is_empty())
    });
    Ok(Some(Value::Object(out)))
}

/// What an artifact with several mods asks the player.
#[derive(Default)]
struct Choices {
    choices: Vec<Value>,
    /// Which mods that exclude another are on.
    facts: Vec<Value>,
    options: Vec<Value>,
}

/// The mods of an artifact, by the names of their folders.
struct Item<'p> {
    mods: Vec<Contained<'p>>,
    /// Which the game loads, or all of them when it loads none: the others are off.
    may: Vec<bool>,
    /// What each requires of the others, one of each id.
    inside: Vec<Vec<usize>>,
    /// What each requires from elsewhere, for the others it requires too.
    outside: Vec<BTreeSet<String>>,
    /// The mods each of which excludes all the others, one of which may be on; most
    /// are alone.
    groups: Vec<Vec<usize>>,
}

impl<'p> Item<'p> {
    fn of(mods: Vec<Contained<'p>>) -> Self {
        let inside: Vec<Vec<usize>> = mods
            .iter()
            .enumerate()
            .map(|(own, it)| {
                let required = it.info.requires.iter().filter_map(|id| find(&mods, id));
                required.filter(|other| *other != own).collect()
            })
            .collect();
        let outside = (0..mods.len())
            .map(|at| {
                let mut all = vec![at];
                let mut next = 0;
                while let Some(&at) = all.get(next) {
                    let more = inside[at].iter().filter(|other| !all.contains(other));
                    let more: Vec<usize> = more.copied().collect();
                    all.extend(more);
                    next += 1;
                }
                let ids = all.iter().flat_map(|&at| &mods[at].info.requires);
                let ids = ids.filter(|id| find(&mods, id).is_none());
                ids.cloned().collect()
            })
            .collect();
        let mut may: Vec<bool> = mods.iter().map(|it| it.fit == Fit::Loads).collect();
        if !may.contains(&true) {
            may.fill(true);
        }
        let groups = groups(&mods);
        Self {
            mods,
            may,
            inside,
            outside,
            groups,
        }
    }

    /// Whether one of the mods is the mod `id`.
    fn has(&self, id: &str) -> bool {
        find(&self.mods, id).is_some()
    }

    /// What each requires from elsewhere and some other mod does not: it adds to
    /// something else.
    fn extra(&self, at: usize) -> Vec<&str> {
        let extra = self.outside[at].iter().filter(|id| {
            let mut others = self.outside.iter().zip(&self.may);
            others.any(|(others, may)| *may && !others.contains(*id))
        });
        extra.map(String::as_str).collect()
    }

    /// Which mods are on unless the player says otherwise.
    fn on(&self) -> Vec<bool> {
        let may = &self.may;
        let mut on = vec![false; self.mods.len()];
        for group in &self.groups {
            let Some(&first) = group.iter().find(|&&at| may[at]) else {
                continue;
            };
            // One that stands in for another of them adds to nothing else.
            let mut others = self.mods.iter().enumerate();
            let stands_in =
                others.any(|(other, mods)| other != first && exclude(mods, &self.mods[first]));
            on[first] = stands_in || self.extra(first).is_empty();
        }
        // None without what it requires, nor beside one that excludes it.
        loop {
            let lacks = |at: usize| self.inside[at].iter().any(|&other| !on[other]);
            let beside = |at: usize| {
                (0..at).any(|other| on[other] && exclude(&self.mods[at], &self.mods[other]))
            };
            let wrong = (0..on.len()).find(|&at| on[at] && (lacks(at) || beside(at)));
            match wrong {
                Some(at) => on[at] = false,
                None => break,
            }
        }
        if !on.contains(&true) {
            // Each adds to something else: the first is what the player came for.
            let mut open = vec![(0..on.len()).find(|&at| may[at]).unwrap_or(0)];
            while let Some(at) = open.pop() {
                if !on[at] {
                    on[at] = true;
                    open.extend(&self.inside[at]);
                }
            }
        }
        on
    }

    /// The order the mods come in: by their folders, each after those of the others
    /// it requires, and where that leaves it free, those it asks to load after.
    fn order(&self) -> Vec<usize> {
        let count = self.mods.len();
        let names = |ids: &[String], other: usize| ids.iter().any(|id| is(&self.mods[other], id));
        let hinted = |at: usize, other: usize| {
            names(&self.mods[at].info.after, other) || names(&self.mods[other].info.before, at)
        };
        let mut order: Vec<usize> = Vec::with_capacity(count);
        while order.len() < count {
            let left: Vec<usize> = (0..count).filter(|at| !order.contains(at)).collect();
            let needs = |at: usize| self.inside[at].iter().any(|other| left.contains(other));
            let waits = |at: usize| left.iter().any(|&other| other != at && hinted(at, other));
            let next = left
                .iter()
                .find(|&&at| !needs(at) && !waits(at))
                .or_else(|| left.iter().find(|&&at| !needs(at)));
            // Two that require each other load all the same.
            order.push(*next.unwrap_or(&left[0]));
        }
        order
    }

    /// What the player may choose among the mods, `on` being the defaults, and the
    /// files each choice installs, in `order`.
    fn choices(&self, paths: &[&str], on: &[bool], order: &[usize]) -> Choices {
        let group_of = |at: usize| {
            let group = self.groups.iter().find(|group| group.contains(&at));
            group.expect("every mod is in a group")
        };
        let choice_of = |at: usize| self.value_of(group_of(at)[0]);
        let value = |at: usize| match group_of(at).len() {
            1 => "yes",
            _ => self.value_of(at),
        };
        // Where the choice of a mod comes: none waits for a later one, so no two wait
        // for each other.
        let rank = |at: usize| order.iter().position(|other| group_of(at).contains(other));
        // A mod is offered while those of the others it requires are on, and none that
        // excludes it is.
        let excluding = |at: usize| {
            let others = (0..self.mods.len()).filter(move |&other| rank(other) < rank(at));
            others.filter(move |&other| exclude(&self.mods[at], &self.mods[other]))
        };
        let is_on = |at: usize| format!("{} is on", self.value_of(at));
        let when = |at: usize| {
            let required = self.inside[at]
                .iter()
                .filter(|&&other| rank(other) < rank(at));
            let required =
                required.map(|&other| (choice_of(other).to_owned(), json!([value(other)])));
            let excluding = excluding(at).map(|other| (is_on(other), json!([""])));
            let term: Map<String, Value> = required.chain(excluding).collect();
            (!term.is_empty()).then(|| json!([term]))
        };
        let with = |mut value: Value, when: Option<Value>| {
            if let Some(when) = when {
                value["when"] = when;
            }
            value
        };

        let mut choices: Vec<Value> = Vec::new();
        for &at in order {
            let group = group_of(at);
            let id = choice_of(at);
            if choices.iter().any(|choice| choice["id"] == id) {
                continue;
            }
            if let [at] = group[..] {
                let choice = json!({
                    "id": id,
                    "name": self.label(at, on),
                    "default": if on[at] { "yes" } else { "no" },
                    "values": [{ "id": "yes", "name": "Yes" }, { "id": "no", "name": "No" }],
                });
                choices.push(with(choice, when(at)));
                continue;
            }
            let values = group.iter().map(|&at| {
                with(
                    json!({ "id": value(at), "name": self.label(at, on) }),
                    when(at),
                )
            });
            let none = json!({ "id": NONE, "name": "None" });
            choices.push(json!({
                "id": id,
                "name": "Variant",
                "default": group.iter().find(|&&at| on[at]).map_or(NONE, |&at| value(at)),
                "values": values.chain([none]).collect::<Vec<Value>>(),
            }));
        }
        let options = order.iter().map(|&at| {
            json!({
                "id": self.value_of(at),
                "files": placed(paths, &self.mods[at]),
                "when": [{ choice_of(at): [value(at)] }],
            })
        });
        let asked: BTreeSet<usize> = order.iter().flat_map(|&at| excluding(at)).collect();
        let facts = asked.into_iter().map(|at| {
            let case = json!({ "is": "yes", "when": [{ choice_of(at): [value(at)] }] });
            json!({ "id": is_on(at), "cases": [case] })
        });
        Choices {
            options: options.collect(),
            facts: facts.collect(),
            choices,
        }
    }

    /// What tells a mod from the others: its id, or its folder when two have one id.
    fn value_of(&self, at: usize) -> &str {
        let own = &self.mods[at];
        let mut same = self
            .mods
            .iter()
            .filter(|other| other.info.id == own.info.id);
        match same.nth(1) {
            Some(_) => own.path(),
            None => &own.info.id,
        }
    }

    /// What the choice of a mod is called, and why it is off.
    fn label(&self, at: usize, on: &[bool]) -> String {
        let own = &self.mods[at];
        let title = own.info.title();
        let mut same = self.mods.iter().filter(|other| other.info.title() == title);
        let title = match same.nth(1) {
            Some(_) => format!("{title}, {}", own.folder()),
            None => title.to_owned(),
        };
        let extra = self.extra(at);
        match &own.fit {
            Fit::MadeFor(versions) if !self.may[at] => {
                format!("{title} (for version {versions} of the game)")
            }
            _ if !on[at] && !extra.is_empty() => format!("{title} (needs {})", extra.join(", ")),
            _ => title,
        }
    }
}

/// Whether `own` is the mod `id`, by a former id too.
fn is(own: &Contained<'_>, id: &str) -> bool {
    own.info.id == id || own.info.renamed_from.iter().any(|old| old == id)
}

/// The first of `mods` that is the mod `id`, one the game loads before any other.
fn find(mods: &[Contained<'_>], id: &str) -> Option<usize> {
    let first = |loads: bool, own: bool| {
        mods.iter().position(|it| {
            (!loads || it.fit == Fit::Loads) && if own { it.info.id == id } else { is(it, id) }
        })
    };
    first(true, true)
        .or_else(|| first(true, false))
        .or_else(|| first(false, false))
}

/// Whether the two never load together: one says so, or they have one id, and so one
/// folder.
fn exclude(one: &Contained<'_>, other: &Contained<'_>) -> bool {
    let says = |one: &Contained<'_>, other: &Contained<'_>| {
        one.info.incompatible.iter().any(|id| is(other, id))
    };
    let folder = |it: &Contained<'_>| folder_name(&it.info.id).to_lowercase();
    says(one, other) || says(other, one) || folder(one) == folder(other)
}

/// The mods of `mods` in groups where each excludes every other. Most are alone, and so
/// is each of several that one excludes and that do not exclude each other.
fn groups(mods: &[Contained<'_>]) -> Vec<Vec<usize>> {
    let excluded = |at: usize| {
        let all = 0..mods.len();
        let excluded = all.filter(|&other| other == at || exclude(&mods[at], &mods[other]));
        excluded.collect::<Vec<usize>>()
    };
    let by_mod: Vec<Vec<usize>> = (0..mods.len()).map(excluded).collect();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (at, own) in by_mod.iter().enumerate() {
        let group = match own.iter().all(|&other| by_mod[other] == *own) {
            true => own.clone(),
            false => vec![at],
        };
        if !groups.contains(&group) {
            groups.push(group);
        }
    }
    groups
}

/// The mod `id` in umodm's lists, whose names hold no space and no `@`.
fn called(id: &str) -> String {
    id.replace(|c: char| c.is_whitespace() || c == '@', "_")
}

/// The name of a `<name>@<version>`.
fn name_of(provided: &str) -> &str {
    provided.split('@').next().unwrap_or(provided)
}

fn push(list: &mut Vec<String>, id: String) {
    if !list.contains(&id) {
        list.push(id);
    }
}

/// The files of `own`, each with where it lands.
fn placed(paths: &[&str], own: &Contained<'_>) -> Vec<Value> {
    let folder = folder_name(&own.info.id);
    let files = paths.iter().filter_map(|path| {
        let rest = path.strip_prefix(own.root)?;
        Some(json!({ "file": path, "to": format!("userdata:mods/{folder}/{rest}") }))
    });
    files.collect()
}

/// The folder of the mod `id`, under a name Windows can hold.
fn folder_name(id: &str) -> String {
    const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];
    let refused = |c: char| c < ' ' || r#"<>:"/\|?*"#.contains(c);
    let name = id.replace(refused, "_");
    let name = name.trim_end_matches(['.', ' ']);
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_lowercase();
    let port = stem.strip_prefix("com").or(stem.strip_prefix("lpt"));
    let is_device = DEVICES.contains(&stem.as_str())
        || port.is_some_and(|port| matches!(port.as_bytes(), [b'1'..=b'9']));
    // The game lists no folder of this name.
    let is_example = name.eq_ignore_ascii_case("examplemod");
    if name.is_empty() || is_device || is_example {
        return format!("_{name}");
    }
    name.to_owned()
}

/// The map whose `map.info` is `path`, in one of the folders the game reads.
fn map_of<'p>(path: &'p str, read: &[&str]) -> Option<&'p str> {
    let rest = read.iter().find_map(|folder| path.strip_prefix(folder))?;
    let parts: Vec<&str> = rest.split('/').collect();
    let [media, maps, map, file] = parts[..] else {
        return None;
    };
    let is = |part: &str, name: &str| part.eq_ignore_ascii_case(name);
    // A `;` goes between two maps of a server's list.
    let lists = map != OWN_MAP && !map.contains(';');
    (lists && is(media, "media") && is(maps, "maps") && is(file, "map.info")).then_some(map)
}

/// What to say of the files outside the folders of the mods, `roots`.
fn outside_note(paths: &[&str], roots: &[&str]) -> Option<String> {
    let outside: Vec<&&str> = paths
        .iter()
        .filter(|path| !roots.iter().any(|root| path.starts_with(root)))
        .filter(|path| !is_doc(path))
        .collect();
    let path = outside.first()?;
    Some(match outside.len() - 1 {
        0 => format!("{path} was not installed because it is outside the mod's folder"),
        more => format!(
            "{path} and {more} more were not installed because they are outside the mod's folder"
        ),
    })
}

fn is_left_out(path: &str) -> bool {
    path.split('/').any(|part| LEFT_OUT.contains(&part))
}

/// Whether a file beside the mods' folders is for people to read, or for the Workshop
/// (`workshop.txt`, `preview.png`).
fn is_doc(path: &str) -> bool {
    let extension = path.rsplit_once('.').map(|(_, ext)| ext.to_lowercase());
    extension.is_some_and(|ext| {
        [
            "txt", "md", "pdf", "png", "jpg", "jpeg", "gif", "url", "html", "rtf",
        ]
        .contains(&ext.as_str())
    })
}

/// `text` as an id: lowercase ASCII letters and digits, every other run of
/// characters one `-`, none at either end.
fn slug(text: &str) -> String {
    let parts = text.split(|c: char| !c.is_ascii_alphanumeric());
    let parts: Vec<String> = parts
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    parts.join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    const B42: Option<Version> = Some(Version::new(42, 23, 0));
    const B41: Option<Version> = Some(Version::new(41, 78, 0));

    fn run(files: &[(&str, &str)], game: Option<Version>) -> Option<Value> {
        let paths: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
        let bytes = |path: &str| {
            let file = files.iter().find(|(own, _)| *own == path);
            file.map(|(_, text)| text.as_bytes())
        };
        compile(&paths, &bytes, game).unwrap()
    }

    /// What the `mod.info` of a mod alone says of the game's version.
    fn said(files: &[(&str, &str)], game: Option<Version>, file: &str) -> Value {
        let mut compiled = run(files, game).unwrap();
        let metadata = compiled["metadata"].as_object_mut().unwrap();
        assert!(metadata.contains_key(file), "{file}: {metadata:?}");
        metadata[file].take()
    }

    #[test]
    fn the_game_reads_the_folder_of_its_version() {
        let files = [
            ("mods/A/mod.info", "id=A\nname=Old"),
            ("mods/A/42/mod.info", "id=A\nrequire=\\Early"),
            (
                "mods/A/42.13/mod.info",
                "id=A\nrequire=\\Lib,\\Other Lib\nversionMax=42.23",
            ),
            ("mods/A/42.30/mod.info", "id=A\nrequire=\\Late"),
            ("mods/A/common/media/maps/Town/map.info", ""),
            ("mods/A/42.13/media/maps/Lake/map.info", ""),
            ("mods/A/42.13/media/maps/Muldraugh, KY/map.info", ""),
            ("mods/A/42/media/maps/Gone/map.info", ""),
            ("mods/A/media/maps/Oldtown/map.info", ""),
            // A mod.info deeper in a mod is no mod.
            ("mods/A/42.13/media/sub/mod.info", "id=Sub"),
        ];
        let compiled = run(&files, B42).unwrap();
        assert_eq!(compiled["depends"], json!(["Lib", "Other_Lib"]));
        assert_eq!(compiled["titles"]["Other_Lib"], "Other Lib");
        assert_eq!(
            compiled["metadata"],
            json!({
                "mods/A/42.13/mod.info": { "ModId": "A" },
                "mods/A/common/media/maps/Town/map.info": { "Map": "Town" },
                "mods/A/42.13/media/maps/Lake/map.info": { "Map": "Lake" },
            })
        );
        // Every file goes in, for the game's next version.
        assert_eq!(compiled["files"].as_array().unwrap().len(), files.len());

        let compiled = run(&files, B41).unwrap();
        assert_eq!(compiled["name"], "Old");
        assert_eq!(
            compiled["metadata"],
            json!({
                "mods/A/mod.info": { "ModId": "A" },
                "mods/A/media/maps/Oldtown/map.info": { "Map": "Oldtown" },
            })
        );
        // Nobody knows the version: the newest, and no word on whether it fits.
        let compiled = run(&files, None).unwrap();
        assert_eq!(compiled["depends"], json!(["Late"]));
        assert_eq!(compiled["metadata"]["mods/A/42.30/mod.info"]["ModId"], "A");
    }

    #[test]
    fn a_mod_for_another_version_says_which() {
        let made_for = |text: &str| json!({ "MadeFor": text });
        let old = [("A/mod.info", "id=A")];
        assert_eq!(said(&old, B42, "A/mod.info"), made_for("41"));
        let next = [("A/mod.info", "id=A"), ("A/42.24/mod.info", "id=A")];
        assert_eq!(
            said(&next, B42, "A/42.24/mod.info"),
            made_for("42.24 or newer")
        );
        let new = [
            ("42/mod.info", "id=A\nversionMin=42.12.0"),
            ("42.20/mod.info", "id=A"),
        ];
        assert_eq!(said(&new, B41, "42/mod.info"), made_for("42.12 or newer"));
        let common = [("common/mod.info", "id=A")];
        assert_eq!(
            said(&common, B41, "common/mod.info"),
            made_for("42 or newer")
        );
        let past = [("42.13/mod.info", "id=A\nversionMin=42.13\nversionMax=42.21")];
        assert_eq!(
            said(&past, B42, "42.13/mod.info"),
            made_for("42.13 to 42.21")
        );
        // Build 41 never looks at a patch, and 42.23 is any 42.23.
        let last = [("mod.info", "id=A\nversionMin=41.78.16\nversionMax=41.78.16")];
        assert_eq!(said(&last, B41, "mod.info"), json!({ "ModId": "A" }));
        let patch = [("42/mod.info", "id=A\nversionMax=42.23")];
        let game = Some(Version::new(42, 23, 4));
        assert_eq!(said(&patch, game, "42/mod.info"), json!({ "ModId": "A" }));

        let compiled = run(&[("42/mod.info", "id=A\nversionMin=42")], B42).unwrap();
        assert!(
            compiled["notes"][0]
                .as_str()
                .unwrap()
                .contains("versionMin=42")
        );
        assert_eq!(compiled["metadata"], json!({}));
    }

    #[test]
    fn a_mod_lands_in_a_folder_every_system_has() {
        let to = |id: &str| {
            let compiled = run(&[("x/common/mod.info", &format!("id={id}"))], B42).unwrap();
            let to = compiled["files"][0]["to"].as_str().unwrap().to_owned();
            to.trim_end_matches("/common/mod.info").to_owned()
        };
        assert_eq!(to("My Mod"), "userdata:mods/My Mod");
        assert_eq!(to("A: B?."), "userdata:mods/A_ B_");
        assert_eq!(to("Com1"), "userdata:mods/_Com1");
        assert_eq!(to("ExampleMod"), "userdata:mods/_ExampleMod");
        assert_eq!(to(".."), "userdata:mods/_");
    }

    #[test]
    fn mods_that_exclude_each_other_are_one_choice() {
        let files = [
            ("mods/B/42/mod.info", "id=B\nname=Bare\nincompatible=A"),
            (
                "mods/A/42/mod.info",
                "id=A\nname=All\nrequire=Lib\nincompatible=Rival,C",
            ),
            ("mods/C/42/mod.info", "id=C\nname=Calm\nincompatible=B"),
            ("mods/Skin/42/mod.info", "id=Skin\nrequire=A"),
            ("mods/workshop.txt", ""),
            ("tool.exe", ""),
        ];
        let compiled = run(&files, B42).unwrap();
        assert_eq!(compiled["name"], "");
        assert_eq!(
            compiled["choice"],
            json!([
                { "id": "A", "name": "Variant", "default": "A", "values": [
                    { "id": "A", "name": "All" },
                    { "id": "B", "name": "Bare" },
                    { "id": "C", "name": "Calm" },
                    { "id": "none", "name": "None" },
                ] },
                { "id": "Skin", "name": "Skin (needs Lib)", "default": "no",
                  "values": [{ "id": "yes", "name": "Yes" }, { "id": "no", "name": "No" }],
                  "when": [{ "A": ["A"] }] },
            ])
        );
        assert_eq!(compiled["option"][1]["when"], json!([{ "A": ["B"] }]));
        assert_eq!(compiled["depends"], json!(["Lib"]));
        assert_eq!(compiled["conflicts"], json!(["A", "Rival"]));
        assert_eq!(compiled["provides"], json!(["A", "B", "C", "Skin"]));
        assert!(
            compiled["notes"][0]
                .as_str()
                .unwrap()
                .starts_with("tool.exe")
        );
    }

    #[test]
    fn a_mod_that_excludes_several_hides_them_while_it_is_on() {
        let files = [
            (
                "mods/All/42/mod.info",
                "id=All\nincompatible=Rails,Stairs,Rival",
            ),
            ("mods/Rails/42/mod.info", "id=Rails"),
            ("mods/Stairs/42/mod.info", "id=Stairs"),
        ];
        let compiled = run(&files, B42).unwrap();
        let fact = json!({
            "id": "All is on", "cases": [{ "is": "yes", "when": [{ "All": ["yes"] }] }],
        });
        assert_eq!(compiled["fact"], json!([fact]));
        assert_eq!(compiled["choice"][0]["default"], "yes");
        for at in [1, 2] {
            let choice = &compiled["choice"][at];
            assert_eq!(choice["default"], "no");
            assert_eq!(choice["when"], json!([{ "All is on": [""] }]));
        }
        assert_eq!(compiled["conflicts"], json!(["All", "Rival"]));
    }

    #[test]
    fn an_add_on_for_another_mod_is_off_until_asked_for() {
        let files = [
            (
                "mods/A patch/42/mod.info",
                "id=Patch\nname=Patch\nrequire=Base,Trucks",
            ),
            ("mods/Base/42/mod.info", "id=Base\nrequire=Lib"),
            ("mods/More/42/mod.info", "id=More\nrequire=Base"),
            ("mods/Old/mod.info", "id=Old"),
        ];
        let compiled = run(&files, B42).unwrap();
        let choice = |at: usize, field: &str| compiled["choice"][at][field].clone();
        // What a mod requires comes before it.
        assert_eq!(choice(0, "id"), "Base");
        assert_eq!(choice(0, "default"), "yes");
        assert_eq!(choice(1, "name"), "Patch (needs Trucks)");
        assert_eq!(choice(1, "default"), "no");
        assert_eq!(choice(1, "when"), json!([{ "Base": ["yes"] }]));
        assert_eq!(choice(2, "default"), "yes");
        assert_eq!(choice(3, "name"), "Old (for version 41 of the game)");
        assert_eq!(choice(3, "default"), "no");
        assert_eq!(compiled["depends"], json!(["Lib"]));
        assert_eq!(compiled["conflicts"], json!(["Base", "More"]));
        // In build 41, that one is all the game loads.
        let compiled = run(&files, B41).unwrap();
        let choices = compiled["choice"].as_array().unwrap();
        let on = choices.iter().filter(|choice| choice["default"] == "yes");
        assert_eq!(on.map(|it| &it["id"]).collect::<Vec<_>>(), ["Old"]);
        assert!(compiled.get("depends").is_none());
    }

    #[test]
    fn two_mods_of_one_id_are_never_both_on() {
        let files = [
            ("mods/Mod/mod.info", "id=Mod\nname=Mod"),
            ("mods/Mod 42/42/mod.info", "id=Mod\nname=Mod"),
            ("mods/More/42/mod.info", "id=More\nrequire=Mod"),
        ];
        let default = |game| run(&files, game).unwrap()["choice"][0]["default"].clone();
        assert_eq!(default(B41), "mods/Mod");
        assert_eq!(default(B42), "mods/Mod 42");
        let values = run(&files, B42).unwrap()["choice"][0]["values"].clone();
        assert_eq!(values[0]["name"], "Mod, Mod (for version 41 of the game)");
        assert_eq!(values[1]["name"], "Mod, Mod 42");
        // What requires it goes by the one the game loads.
        let more = run(&files, B42).unwrap()["choice"][1].clone();
        assert_eq!(more["default"], "yes");
        assert_eq!(more["when"], json!([{ "mods/Mod": ["mods/Mod 42"] }]));
    }

    #[test]
    fn each_adding_to_something_else_leaves_one_on() {
        let files = [
            ("mods/A/42/mod.info", "id=A\nrequire=X"),
            ("mods/B/42/mod.info", "id=B\nrequire=Y"),
        ];
        let compiled = run(&files, B42).unwrap();
        assert_eq!(compiled["choice"][0]["default"], "yes");
        assert_eq!(compiled["choice"][1]["default"], "no");
        assert_eq!(compiled["depends"], json!(["X"]));
    }

    #[test]
    fn an_archive_with_no_mod_or_an_installer_is_left_to_umodm() {
        assert!(run(&[("media/lua/a.lua", "")], B42).is_none());
        let installer = [("42/mod.info", "id=A"), ("fomod/ModuleConfig.xml", "")];
        assert!(run(&installer, B42).is_none());
    }
}
