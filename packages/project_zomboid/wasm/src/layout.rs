//! Where the mods of an artifact lie, and which folders of each the game reads.
//!
//! Build 41 reads a mod's own folder, `mod.info` and `media/`. Build 42 reads
//! `common/`, then over it the folder of the newest version that is not newer than
//! the game, `42.13/`, whose `mod.info` it takes before that of `common/`. It never
//! reads the mod's own folder (`zombie.ZomboidFileSystem.getModVersionDirName` and
//! `zombie.gameStates.ChooseGameInfo.readModInfoAux`, 42.23).

use crate::info::Info;
use crate::version::{BUILD_42, Version, span};

const FILE: &str = "mod.info";

/// The folders beside those of each version, for all of them.
const COMMON: &str = "common";

/// Whether the game loads a mod.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fit {
    Loads,
    /// Only other versions of the game do: `42.24 or newer`.
    MadeFor(String),
    /// None does, for this line of its `mod.info`.
    Broken(String),
}

/// One mod of an artifact.
#[derive(Debug)]
pub struct Contained<'p> {
    /// Its folder with a `/` at the end; empty at the artifact's top.
    pub root: &'p str,
    /// The `mod.info` the game reads; of a mod it does not load, the nearest one.
    pub file: &'p str,
    pub info: Info,
    pub fit: Fit,
    /// The folders the game reads its files from, as `root` is written.
    pub read: Vec<&'p str>,
}

impl<'p> Contained<'p> {
    /// Its folder's path, as people see it.
    pub fn path(&self) -> &'p str {
        self.root.trim_end_matches('/')
    }

    /// Its folder's name, which the game goes by when it lists the mods.
    pub fn folder(&self) -> &'p str {
        last(self.path())
    }
}

/// A folder for one version of the game.
struct VersionFolder<'p> {
    version: Version,
    root: &'p str,
    file: Option<&'p str>,
}

fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The folder a file is in, with its `/`.
fn folder_of(path: &str) -> &str {
    &path[..path.rfind('/').map_or(0, |at| at + 1)]
}

/// The folder of the mod whose `mod.info` is `path`.
fn root_of(path: &str) -> Option<&str> {
    let own = folder_of(path);
    if !path[own.len()..].eq_ignore_ascii_case(FILE) {
        return None;
    }
    let trimmed = own.trim_end_matches('/');
    let above = folder_of(trimmed);
    let name = last(trimmed);
    // A mod may itself be called `common`, or a number.
    let is_mod = last(above.trim_end_matches('/')).eq_ignore_ascii_case("mods");
    // The folder of the mods is none of them, whatever its author left in it.
    if name.eq_ignore_ascii_case("mods") && !is_mod {
        return None;
    }
    let of_mod = name.eq_ignore_ascii_case(COMMON) || Version::of_folder(name).is_some();
    Some(if of_mod && !is_mod { above } else { own })
}

/// The folders of the mods among `paths`, by their names.
pub fn roots<'p>(paths: &[&'p str]) -> Vec<&'p str> {
    let mut found: Vec<&str> = paths.iter().filter_map(|path| root_of(path)).collect();
    found.sort_by_key(|root| (root.matches('/').count(), *root));
    let mut roots: Vec<&str> = Vec::new();
    for root in found {
        // A folder inside a mod's is that mod's own affair.
        if !roots.iter().any(|known| root.starts_with(known)) {
            roots.push(root);
        }
    }
    let name = |root: &str| last(root.trim_end_matches('/')).to_lowercase();
    roots.sort_by_cached_key(|root| (name(root), *root));
    roots
}

/// Reads the mod in the folder `root` for the version `game`; for the newest it
/// has when nobody knows that.
pub fn read<'p, 'b>(
    root: &'p str,
    paths: &[&'p str],
    bytes: &dyn Fn(&str) -> Option<&'b [u8]>,
    game: Option<Version>,
) -> Result<Contained<'p>, String> {
    let mut own = None;
    let mut common: (Option<&str>, Option<&str>) = (None, None);
    let mut versions: Vec<VersionFolder<'_>> = Vec::new();
    for path in paths {
        let Some(rest) = path.strip_prefix(root) else {
            continue;
        };
        let Some((name, file)) = rest.split_once('/') else {
            if rest.eq_ignore_ascii_case(FILE) {
                own = Some(*path);
            }
            continue;
        };
        let folder = &path[..root.len() + name.len() + 1];
        let file = file.eq_ignore_ascii_case(FILE).then_some(*path);
        if name.eq_ignore_ascii_case(COMMON) {
            common = (Some(folder), common.1.or(file));
        } else if let Some(version) = Version::of_folder(name) {
            match versions.iter_mut().find(|known| known.root == folder) {
                Some(known) => known.file = known.file.or(file),
                None => versions.push(VersionFolder {
                    version,
                    root: folder,
                    file,
                }),
            }
        }
    }
    versions.sort_by_key(|folder| (folder.version, folder.root));

    let info = |file: &'p str| -> Result<Info, String> {
        let read = bytes(file).ok_or_else(|| format!("{file} could not be read"))?;
        let name = last(root.trim_end_matches('/'));
        let in_41 = own == Some(file) && !name.is_empty();
        Ok(Info::read(read, in_41.then_some(name)))
    };
    let loaded = |file: &'p str, read: Vec<&'p str>| -> Result<Contained<'p>, String> {
        let info = info(file)?;
        let fit = match (&info.broken, game) {
            (Some(line), _) => Fit::Broken(line.clone()),
            (None, Some(game)) if !info.loads_in(game) => Fit::MadeFor(span(info.min, info.max)),
            _ => Fit::Loads,
        };
        Ok(Contained {
            root,
            file,
            info,
            fit,
            read,
        })
    };
    let other = |file: &'p str, made_for: String| -> Result<Contained<'p>, String> {
        Ok(Contained {
            root,
            file,
            info: info(file)?,
            fit: Fit::MadeFor(made_for),
            read: Vec::new(),
        })
    };

    let from_42 = game.is_none_or(|game| game >= BUILD_42);
    if from_42 {
        let best = versions.iter().rfind(|folder| match game {
            Some(game) => folder.version <= game.minor_only(),
            None => folder.file.is_some(),
        });
        let file = best.and_then(|folder| folder.file).or(common.1);
        if let Some(file) = file {
            let read = common.0.into_iter().chain(best.map(|folder| folder.root));
            return loaded(file, read.collect());
        }
    }
    if let Some(own) = own {
        return match from_42 && game.is_some() {
            true if versions.iter().all(|folder| folder.file.is_none()) => other(own, "41".into()),
            true => newer(&versions, game, &info, &other),
            false => loaded(own, vec![root]),
        };
    }
    match common.1 {
        // Build 42's alone, in build 41.
        Some(file) => {
            let info = info(file)?;
            let min = info.min.map_or(BUILD_42, |min| min.max(BUILD_42));
            other(file, span(Some(min), info.max))
        }
        None => newer(&versions, game, &info, &other),
    }
}

/// A mod whose folders for a version the game does not read.
fn newer<'p>(
    versions: &[VersionFolder<'p>],
    game: Option<Version>,
    info: &dyn Fn(&'p str) -> Result<Info, String>,
    other: &dyn Fn(&'p str, String) -> Result<Contained<'p>, String>,
) -> Result<Contained<'p>, String> {
    let with_info = versions
        .iter()
        .filter_map(|folder| Some((folder.version, folder.file?)));
    let (newer, older): (Vec<_>, Vec<_>) =
        with_info.partition(|(version, _)| game.is_none_or(|game| *version > game));
    let Some(&(version, file)) = newer.first() else {
        // A folder for the game's version is there, and has no mod.info.
        let &(version, file) = older.last().ok_or("no mod.info could be read")?;
        return other(file, span(Some(version), Some(version)));
    };
    let first = info(file)?.min.map_or(version, |min| min.max(version));
    let last = newer.last().map(|(_, file)| info(file)).transpose()?;
    other(file, span(Some(first), last.and_then(|info| info.max)))
}
