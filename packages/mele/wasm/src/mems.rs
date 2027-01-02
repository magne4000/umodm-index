//! The `.mem` files of a mod, each opened into a folder with its name (`mem`): the texture
//! files the game gets, what goes into the loader's list, and the choices between them.
//! Every `.mem` of a game goes into one DLC folder that umodm makes, after every other.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::compile::{By, Bytes, Choice, Mod, ModOption, NO, Placed, Value, YES, slug, unique};
use crate::mem::{self, IMAGES_AT_HAND, LIST, List, Why};
use crate::merge::{known, shared};
use crate::merges::{Merge, Order};
use crate::mount::Game;
use crate::terms::{Terms, always, is, is_always};

/// How many names a note tells before it counts the others.
const NAMED: usize = 5;

/// A `.mem` of the mod.
struct Package {
    /// The folder it became.
    folder: String,
    /// Its file's name, without the extension.
    name: String,
    game: Game,
    list: List,
    numbers: HashSet<u32>,
}

/// Whether the file at `path` is one that a `.mem` became.
pub fn is_part(path: &str) -> bool {
    let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
    folder.to_ascii_lowercase().ends_with(".mem")
}

/// Adds the textures of the `.mem` files, which became `paths`, to `compiled`, what else
/// the mod has in its `others`.
pub fn add(
    compiled: Option<Mod>,
    paths: &[String],
    others: &[String],
    read: &Bytes<'_>,
) -> Result<Option<Mod>, String> {
    let end = format!("/{LIST}");
    let lists = paths.iter().filter(|path| is_part(path));
    let lists = lists.filter_map(|path| path.strip_suffix(&end));
    let mut packages = Vec::new();
    let mut notes = Vec::new();
    for folder in lists {
        let bytes = read(&format!("{folder}{end}")).ok_or("its list of textures is missing")?;
        let list: List = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        let game = match list.game {
            1 => Game::Le1,
            2 => Game::Le2,
            _ => Game::Le3,
        };
        let file = folder.rsplit('/').next().unwrap_or(folder);
        left(file, &list, &mut notes);
        if list.textures.is_empty() {
            continue;
        }
        if list.textures.iter().all(|texture| texture.same) {
            notes.push(format!(
                "{file} was not installed: it only puts the game's own textures back. Turning \
                 the mod off does that"
            ));
            continue;
        }
        packages.push(Package {
            folder: folder.to_owned(),
            name: file[..file.len() - ".mem".len()].to_owned(),
            game,
            numbers: list.textures.iter().map(|texture| texture.crc).collect(),
            list,
        });
    }
    if packages.is_empty() && notes.is_empty() {
        return Ok(compiled);
    }
    if packages.is_empty() && compiled.is_none() {
        return Err(format!("nothing to install: {}", notes.join(". ")));
    }

    let others = others
        .iter()
        .map(String::as_str)
        .filter(|path| !is_read(path));
    let others: Vec<&str> = others.collect();
    if compiled.is_none() && !others.is_empty() {
        notes.push(format!("not installed: {}", some(&others)));
    }
    let is_alone = compiled.is_none() && packages.len() == 1;
    let mut out = compiled.unwrap_or_default();
    out.notes.append(&mut notes);
    if is_alone && out.name.is_empty() {
        out.name.clone_from(&packages[0].name);
        out.id = slug(&out.name);
    }
    let mut tables: BTreeMap<Game, BTreeMap<u32, Vec<String>>> = BTreeMap::new();
    for package in &packages {
        tables.entry(package.game).or_insert_with(|| {
            let mut paths: BTreeMap<u32, Vec<String>> = BTreeMap::new();
            let game = mem::game(package.list.game).unwrap_or(crate::merge::package::Game::Le3);
            for row in known::table(game) {
                paths.entry(row.crc).or_default().push(row.path);
            }
            paths
        });
    }
    let mut taken: BTreeSet<String> = out.choices.iter().map(|c| c.id.clone()).collect();
    for group in versions(&packages) {
        let whens = match &group[..] {
            [_] if is_alone => vec![always()],
            [only] => vec![one(&mut out, &mut taken, &only.name)],
            several => one_of(&mut out, &mut taken, several),
        };
        for (package, when) in group.iter().zip(whens) {
            install(&mut out, package, &tables[&package.game], &when);
        }
    }
    Ok(Some(out))
}

/// Says which textures of `file` umodm does not install.
fn left(file: &str, list: &List, notes: &mut Vec<String>) {
    let mut by: BTreeMap<Why, Vec<&str>> = BTreeMap::new();
    for left in &list.left {
        by.entry(left.why).or_default().push(&left.name);
    }
    for (why, names) in by {
        let reason = match why {
            Why::Film => "umodm cannot replace films in the game's files",
            Why::Unknown => "the game has no such texture",
            Why::Format => "the game stores them in another format",
            Why::Shape => "their shape or sizes do not fit the game",
        };
        let names = some(&names);
        notes.push(format!("not installed from {file}, as {reason}: {names}"));
    }
}

/// The first of `names`, and how many more there are.
fn some(names: &[&str]) -> String {
    let more = names.len().saturating_sub(NAMED);
    let named = names[..names.len() - more].join(", ");
    match more {
        0 => named,
        more => format!("{named} and {more} more"),
    }
}

/// Whether the file at `path` is for the player to read, or the textures' own source.
fn is_read(path: &str) -> bool {
    const KINDS: [&str; 14] = [
        "txt", "md", "pdf", "rtf", "doc", "docx", "url", "html", "png", "jpg", "jpeg", "gif",
        "psd", "dds",
    ];
    let kind = path.rsplit_once('.').map_or("", |(_, kind)| kind);
    KINDS.iter().any(|known| kind.eq_ignore_ascii_case(known))
}

/// The packages, those that are versions of one another together: most of what the smaller
/// has is in the other too.
fn versions(packages: &[Package]) -> Vec<Vec<&Package>> {
    let mut groups: Vec<Vec<&Package>> = Vec::new();
    for package in packages {
        let same = |other: &&Package| {
            let both = package.numbers.intersection(&other.numbers).count();
            let fewer = package.numbers.len().min(other.numbers.len());
            package.game == other.game && both * 2 > fewer
        };
        match groups.iter_mut().find(|group| group.iter().any(same)) {
            Some(group) => group.push(package),
            None => groups.push(vec![package]),
        }
    }
    groups
}

/// Asks whether to install the package called `name`, and returns while what it is.
fn one(out: &mut Mod, taken: &mut BTreeSet<String>, name: &str) -> Terms {
    let id = unique(taken, &slug(name));
    let value = |id: &str| Value {
        id: id.into(),
        by: By::Player,
        ..Value::default()
    };
    out.choices.push(Choice {
        id: id.clone(),
        name: name.to_owned(),
        default: Some(YES.into()),
        values: vec![value(YES), value(NO)],
        ..Choice::default()
    });
    is(&id, YES)
}

/// Asks which of the `versions` to install, if any, and returns while what each is.
fn one_of(out: &mut Mod, taken: &mut BTreeSet<String>, versions: &[&Package]) -> Vec<Terms> {
    let first = &versions[0].name;
    let same = versions.iter().fold(first.len(), |same, package| {
        let pairs = first.char_indices().zip(package.name.chars());
        let pairs = pairs.take_while(|((_, a), b)| a == b);
        same.min(pairs.last().map_or(0, |((at, a), _)| at + a.len_utf8()))
    });
    let name = first[..same].trim_end_matches(|c: char| !c.is_alphanumeric());
    let name = if name.len() < 3 { first } else { name };
    let id = unique(taken, &slug(name));
    let mut ids = BTreeSet::from([NO.to_owned()]);
    let mut values: Vec<Value> = { versions.iter() }
        .map(|package| Value {
            id: unique(&mut ids, &slug(&package.name)),
            name: package.name.clone(),
            by: By::Player,
            ..Value::default()
        })
        .collect();
    let whens = values.iter().map(|value| is(&id, &value.id)).collect();
    let default = Some(values[0].id.clone());
    values.push(Value {
        id: NO.into(),
        name: "None".into(),
        by: By::Player,
        ..Value::default()
    });
    out.choices.push(Choice {
        id,
        name: name.to_owned(),
        default,
        values,
        ..Choice::default()
    });
    whens
}

/// Installs `package` while `when`. `paths`: those of the textures of its game.
fn install(out: &mut Mod, package: &Package, paths: &BTreeMap<u32, Vec<String>>, when: &Terms) {
    let (list, game) = (&package.list, package.game);
    let folder = format!("game:{}/BioGame/DLC/{}", game.folder(), shared::FOLDER.name);
    let files = list.files.iter().enumerate().map(|(at, guid)| Placed {
        file: format!("{}/{at}.tfc", package.folder),
        to: format!("{folder}/CookedPCConsole/{}.tfc", shared::file(guid, at)),
    });
    let id = shared::file(&list.files[0], 0);
    let member = |name: &str| format!("{}/{name}", package.folder);
    // What only the merge reads lies where no game looks, and stays in the library.
    let read = [LIST, IMAGES_AT_HAND].map(|name| Placed {
        file: member(name),
        to: format!("game:{}/MergeMods/{id}/{name}", game.folder()),
    });
    let files: Vec<Placed> = files.chain(read).collect();
    if is_always(when) {
        out.files.extend(files);
    } else {
        out.options.push(ModOption {
            id: format!("textures-{id}"),
            files,
            when: when.clone(),
        });
    }
    let numbers = list.textures.iter().map(|texture| texture.crc);
    let records = numbers.filter_map(|crc| paths.get(&crc)).flatten().cloned();
    let records: BTreeSet<String> = records.collect();
    let mut merge = |target: &str, records: Vec<String>, members: Vec<String>| {
        out.merges.push(Merge {
            target: format!("{folder}/{target}"),
            records,
            members,
            parts: Vec::new(),
            optional: false,
            always: true,
            when: (!is_always(when)).then(|| when.clone()),
            order: Order {
                plane: textures_plane(game).into(),
                entry: None,
            },
        });
    };
    merge(
        shared::OVERRIDES,
        records.into_iter().collect(),
        vec![member(LIST), member(IMAGES_AT_HAND)],
    );
    // What has the game load the folder is the same for each.
    for file in shared::files(game.of_package()) {
        merge(&file, vec![id.clone()], vec![member(LIST)]);
    }
}

/// The plane of the folder umodm makes in `game`.
pub fn textures_plane(game: Game) -> &'static str {
    match game {
        Game::Le1 => "le1_textures",
        Game::Le2 => "le2_textures",
        Game::Le3 => "le3_textures",
    }
}
