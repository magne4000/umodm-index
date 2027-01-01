//! An archive that holds several mods, each with a `moddesc.ini`: most often one mod, made
//! for each of the three games and their launcher. It is one mod of umodm's, as its page
//! shows it, whose parts are choices: each part is on, and the player may leave one out. Of
//! parts that bring the same files to one game, which are versions of one another, one is
//! chosen.

use std::collections::{BTreeMap, BTreeSet};

use crate::compile::{By, Choice, Mod, ModOption, NO, Value, YES, file_name, slug, unique};
use crate::terms::{Terms, always, and, is, or};

/// A mod of the archive.
pub struct Part<'a> {
    /// Its folder: empty, or with a `/` at the end.
    pub root: &'a str,
    /// The game it is for, as `moddesc.ini` calls it.
    pub game: &'a str,
    pub name: &'a str,
}

impl Part<'_> {
    fn folder(&self) -> &str {
        file_name(self.root.trim_end_matches('/'))
    }

    fn title(&self) -> &str {
        match self.name {
            "" => self.folder(),
            name => name,
        }
    }

    /// What people call the game it is for.
    fn game(&self) -> &str {
        match self.game {
            "LE1" => "Mass Effect",
            "LE2" => "Mass Effect 2",
            "LE3" => "Mass Effect 3",
            "LELAUNCHER" => "Launcher",
            other => other,
        }
    }
}

/// The folders of the mods among `paths`, each empty or with a `/` at the end: what lies
/// in one is a file of that mod.
pub fn roots(paths: &[String]) -> Vec<&str> {
    let name = "moddesc.ini";
    let mut found: Vec<&str> = paths
        .iter()
        .filter(|path| file_name(path).eq_ignore_ascii_case(name))
        .map(|path| &path[..path.len() - name.len()])
        .collect();
    found.sort_by_key(|root| root.len());
    let mut roots: Vec<&str> = Vec::new();
    for root in found {
        if !roots.iter().any(|above| root.starts_with(above)) {
            roots.push(root);
        }
    }
    roots.sort_unstable();
    roots
}

/// The paths `m` brings files to, in lower case. What only the merge reads is none of
/// them.
fn targets(m: &Mod) -> BTreeSet<String> {
    let chosen = m.options.iter().flat_map(|option| &option.files);
    let all = m.files.iter().chain(chosen);
    let all = all.map(|file| file.to.to_ascii_lowercase());
    all.filter(|to| !to.contains("/mergemods/")).collect()
}

/// Parts of which one is installed, and what they all install.
struct Group<'a> {
    parts: Vec<(Part<'a>, Mod)>,
    targets: BTreeSet<String>,
}

/// One mod of all `parts`. One that cannot be read, as it is for another game, is named,
/// and the others stand.
pub fn together(parts: Vec<(Part<'_>, Result<Mod, String>)>) -> Result<Mod, String> {
    let mut out = Mod::default();
    let mut groups: Vec<Group<'_>> = Vec::new();
    for (part, read) in parts {
        let own = match read {
            Ok(own) => own,
            Err(error) => {
                let note = format!("{} was not installed: {error}", part.title());
                out.notes.push(note);
                continue;
            }
        };
        let targets = targets(&own);
        let same = |group: &&mut Group<'_>| !group.targets.is_disjoint(&targets);
        match groups.iter_mut().find(same) {
            Some(group) => {
                group.parts.push((part, own));
                group.targets.extend(targets);
            }
            None => groups.push(Group {
                parts: vec![(part, own)],
                targets,
            }),
        }
    }
    let titles = groups.iter().flat_map(|group| &group.parts);
    let titles: BTreeSet<&str> = titles.map(|(part, _)| part.title()).collect();
    match titles.len() {
        0 => return Err(out.notes.join(". ")),
        1 => {
            let title = titles.into_iter().next().unwrap_or_default();
            (out.id, out.name) = (slug(title), title.to_owned());
        }
        // The archive's own name says what they all are.
        _ => {}
    }

    let games = groups
        .iter()
        .map(|group| group.parts[0].0.game().to_owned());
    let games: Vec<String> = games.collect();
    let mut taken = BTreeSet::new();
    for (group, game) in groups.into_iter().zip(&games) {
        // Its game says which part it is, unless another one is for that game too.
        let alone = games.iter().filter(|other| *other == game).count() == 1;
        let name = if alone {
            game
        } else {
            group.parts[0].0.title()
        };
        let name = name.to_owned();
        let id = unique(&mut taken, &slug(&name));
        match <[_; 1]>::try_from(group.parts) {
            Ok([(part, own)]) => {
                let title = part.title();
                let about = if title == out.name || title == name {
                    ""
                } else {
                    title
                };
                let value = |id: &str, by: By| Value {
                    id: id.into(),
                    by,
                    ..Value::default()
                };
                let root = part.root.to_owned();
                out.choices.push(Choice {
                    id: id.clone(),
                    about: about.to_owned(),
                    name,
                    default: Some(YES.into()),
                    values: vec![value(YES, By::Mod(root.clone())), value(NO, By::Nothing)],
                    root,
                    ..Choice::default()
                });
                add(&mut out, own, &id, &is(&id, YES), &is(&id, NO));
            }
            Err(versions) => one_of(&mut out, &id, name, versions),
        }
    }
    Ok(out)
}

/// Adds the `versions` of one mod as the choice `id`: only the player knows which.
fn one_of(out: &mut Mod, id: &str, name: String, versions: Vec<(Part<'_>, Mod)>) {
    let mut taken = BTreeSet::new();
    let values: Vec<Value> = versions
        .iter()
        .map(|(part, _)| {
            let same = versions.iter().filter(|(other, _)| other.name == part.name);
            let name = match same.count() {
                1 => part.title(),
                _ => part.folder(),
            };
            Value {
                id: unique(&mut taken, &slug(name)),
                name: name.to_owned(),
                by: By::Mod(part.root.to_owned()),
                ..Value::default()
            }
        })
        .collect();
    let ids: Vec<String> = values.iter().map(|value| value.id.clone()).collect();
    out.choices.push(Choice {
        id: id.to_owned(),
        name,
        values,
        ..Choice::default()
    });
    for ((_, own), value) in versions.into_iter().zip(&ids) {
        let others = ids.iter().filter(|other| *other != value);
        let off = BTreeMap::from([(id.to_owned(), others.cloned().collect())]);
        add(
            out,
            own,
            &format!("{id}-{value}"),
            &is(id, value),
            &vec![off],
        );
    }
}

/// Adds the part `own`, called `id`, which is installed while `on` holds, and is not while
/// `off` does. What it asks and knows is called by `id` too, as another part may ask the
/// same of another game.
fn add(out: &mut Mod, own: Mod, id: &str, on: &Terms, off: &Terms) {
    let called = |own: &str| format!("{id}-{own}");
    let renamed = |terms: &Terms| -> Terms {
        let term = |term: &BTreeMap<String, Vec<String>>| {
            let ids = term.iter();
            ids.map(|(own, accepted)| (called(own), accepted.clone()))
                .collect()
        };
        terms.iter().map(term).collect()
    };
    let while_on = |when: Option<&Terms>| and(on, &when.map_or_else(always, renamed));
    append(&mut out.provides, own.provides);
    append(&mut out.depends, own.depends);
    append(&mut out.notes, own.notes);
    out.metadata.extend(own.metadata);
    out.choices
        .extend(own.choices.into_iter().map(|mut choice| {
            choice.id = called(&choice.id);
            choice.when = Some(while_on(choice.when.as_ref()));
            for value in &mut choice.values {
                value.when = value.when.as_ref().map(renamed);
                value.default_when = value.default_when.as_ref().map(renamed);
            }
            choice
        }));
    out.facts.extend(own.facts.into_iter().map(|mut fact| {
        fact.id = called(&fact.id);
        fact
    }));
    out.needs.extend(own.needs.into_iter().map(|mut need| {
        need.when = or(renamed(&need.when), off.clone());
        need
    }));
    if !own.files.is_empty() {
        out.options.push(ModOption {
            id: id.to_owned(),
            files: own.files,
            when: on.clone(),
        });
    }
    out.options
        .extend(own.options.into_iter().map(|mut option| {
            option.id = called(&option.id);
            option.when = while_on(Some(&option.when));
            option
        }));
    out.merges.extend(own.merges.into_iter().map(|mut merge| {
        merge.when = Some(while_on(merge.when.as_ref()));
        merge
    }));
}

/// Two parts may say the same.
fn append(into: &mut Vec<String>, more: Vec<String>) {
    for one in more {
        if !into.contains(&one) {
            into.push(one);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::compile::compile;
    use crate::merges::Starts;

    /// Reads an archive of `mods`, each its folder, its `moddesc.ini` and its files.
    fn read(mods: &[(&str, &str, &[&str])]) -> Result<Mod, String> {
        let mut paths = Vec::new();
        for (root, _, files) in mods {
            paths.push(format!("{root}/moddesc.ini"));
            paths.extend(files.iter().map(|file| format!("{root}/{file}")));
        }
        let bytes = |path: &str| {
            if path.ends_with("Mount.dlc") {
                return Some(&[0xAC; 20][..]);
            }
            let (root, _) = path.split_once("/moddesc.ini")?;
            let known = mods.iter().find(|(own, ..)| *own == root)?;
            Some(known.1.as_bytes())
        };
        let starts = Starts {
            sizes: &|_| 0,
            read: &|_| None,
            wanted: RefCell::default(),
        };
        compile(&paths, &bytes, &starts).map(Option::unwrap)
    }

    /// `<option> while <terms>: <file's game path>` of each option.
    fn shown(m: &Mod) -> Vec<String> {
        let options = m.options.iter().flat_map(|option| {
            let when = option.when.iter().flatten();
            let when: Vec<_> = when
                .map(|(id, is)| format!("{id}={}", is.join("|")))
                .collect();
            let when = when.join(" ");
            let line = move |to: &String| format!("{} while {when}: {to}", option.id);
            option.files.iter().map(|file| &file.to).map(line)
        });
        options.collect()
    }

    const LE1: &str = "[ModInfo]\ngame=LE1\nmodname=Calm\n[BASEGAME]\nnewfiles=a.pcc\n\
                       replacefiles=BIOGame/a.pcc\n";

    #[test]
    fn a_mod_for_each_game_is_one_mod_whose_parts_are_on() {
        let m = read(&[
            ("LE1/Calm", LE1, &["a.pcc"]),
            (
                "LE2/Calm",
                "[ModInfo]\ngame=LE2\nmodname=Calm\n[CUSTOMDLC]\nsourcedirs=DLC_MOD_A\n\
                 incompatiblecustomdlc=DLC_MOD_B\naltfiles=(Condition=COND_MANUAL,\
                 FriendlyName=Blue,ModOperation=OP_SUBSTITUTE,ModFile=DLC_MOD_A/a.pcc,\
                 AltFile=blue.pcc)\n",
                &[
                    "DLC_MOD_A/a.pcc",
                    "DLC_MOD_A/CookedPCConsole/Mount.dlc",
                    "blue.pcc",
                ],
            ),
            (
                "Start/Calm film",
                "[ModInfo]\ngame=LELAUNCHER\nmodname=Calm film\n[LELAUNCHER]\nmoddir=files\n",
                &["files/Content/ME2.bik", "readme.txt"],
            ),
        ])
        .unwrap();
        // Their names differ: the archive's own is the mod's.
        assert_eq!((m.id.as_str(), m.name.as_str()), ("", ""));
        let choices: Vec<_> = m
            .choices
            .iter()
            .map(|c| (&*c.id, &*c.name, &*c.about))
            .collect();
        assert_eq!(
            choices,
            [
                ("mass-effect", "Mass Effect", "Calm"),
                ("mass-effect-2", "Mass Effect 2", "Calm"),
                ("mass-effect-2-blue", "Blue", ""),
                ("launcher", "Launcher", "Calm film"),
            ]
        );
        assert_eq!(m.choices[0].default.as_deref(), Some(YES));
        assert_eq!(m.choices[2].when, Some(is("mass-effect-2", YES)));
        assert_eq!(
            shown(&m),
            [
                "mass-effect while mass-effect=yes: game:Game/ME1/BioGame/a.pcc",
                "mass-effect-2-blue while mass-effect-2=yes mass-effect-2-blue=yes: \
                 game:Game/ME2/BioGame/DLC/DLC_MOD_A/a.pcc",
                "mass-effect-2-dlc while mass-effect-2=yes: \
                 game:Game/ME2/BioGame/DLC/DLC_MOD_A/a.pcc",
                "mass-effect-2-dlc while mass-effect-2=yes: \
                 game:Game/ME2/BioGame/DLC/DLC_MOD_A/CookedPCConsole/Mount.dlc",
                "launcher while launcher=yes: game:Game/Launcher/Content/ME2.bik",
            ]
        );
        // What the second game's part cannot be with matters while that part is on.
        let apart = is("mass-effect-2-dlc/dlc_mod_b", "missing");
        assert_eq!(m.needs[0].when, or(apart, is("mass-effect-2", NO)));
    }

    #[test]
    fn of_versions_of_one_mod_the_player_picks_one() {
        let m = read(&[
            ("Calm/Full", LE1, &["a.pcc"]),
            ("Calm/Light", LE1, &["a.pcc"]),
        ])
        .unwrap();
        assert_eq!(m.name, "Calm");
        let choice = &m.choices[0];
        assert_eq!((&*choice.name, &choice.default), ("Mass Effect", &None));
        let values: Vec<_> = choice.values.iter().map(|value| &*value.name).collect();
        assert_eq!(values, ["Full", "Light"]);
        assert_eq!(
            shown(&m),
            [
                "mass-effect-full while mass-effect=full: game:Game/ME1/BioGame/a.pcc",
                "mass-effect-light while mass-effect=light: game:Game/ME1/BioGame/a.pcc",
            ]
        );
    }

    #[test]
    fn a_part_for_an_older_game_is_named_and_the_others_stand() {
        let old = "[ModInfo]\ngame=ME1\nmodname=Calm (2007)\n";
        let m = read(&[("ME1", old, &[]), ("LE1", LE1, &["a.pcc"])]).unwrap();
        assert_eq!((m.choices.len(), m.options.len()), (1, 1));
        assert!(m.notes[0].starts_with("Calm (2007) was not installed: the mod is for ME1"));
        assert!(read(&[("a", old, &[]), ("b", old, &[])]).is_err());
        // A moddesc.ini in a mod's own folder is a file of it.
        let paths = ["A/moddesc.ini", "A/old/moddesc.ini", "B/moddesc.ini"].map(str::to_owned);
        assert_eq!(roots(&paths), ["A/", "B/"]);
    }
}
