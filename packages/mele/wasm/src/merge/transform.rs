//! The `merge` transform: applies the merges of the plan to one of the
//! game's files, one after the other.

use std::collections::HashMap;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use super::apply::Target;
use super::config::{self, Config};
use super::extra::{self, Manifest};
use super::m3m::Merge;
use super::package::{Game, Package, Parts};
use super::shared::{self, Brought};
use super::types::{Said, Types};
use super::{global_shaders, plots, tables, texts, textures};

/// The fields of a `merge_package` effect a merge needs (SPEC §7).
#[derive(Deserialize)]
struct Effect {
    src: String,
    target: String,
    #[serde(default)]
    records: Vec<String>,
    members: Vec<String>,
    #[serde(default)]
    parts: Vec<Part>,
}

/// A range of a member the merge gets instead of the whole.
#[derive(Deserialize)]
struct Part {
    member: String,
    offset: u64,
}

type Members = HashMap<String, Vec<u8>>;

impl Effect {
    /// Its members of one kind, by their extension, each with its name.
    fn of<'a>(&'a self, kind: &'a str, members: &'a Members) -> impl Iterator<Item = Member<'a>> {
        let own = self.members.iter().filter(move |member| is(member, kind));
        own.map(|member| {
            let bytes = members.get(&format!("{}:{member}", self.src));
            let bytes = bytes.ok_or_else(|| format!("{member} is missing from {}", self.src))?;
            Ok((file_name(member), bytes.as_slice()))
        })
    }

    /// The files of texts it brings, each with the table it is for.
    fn texts(&self, members: &Members) -> Result<Vec<(String, Vec<u8>)>, String> {
        let mut all = Vec::new();
        for member in self.of("xml", members) {
            let (name, bytes) = member?;
            let (_, table) = texts::place(name).ok_or_else(|| unplaced(name))?;
            all.push((table.to_owned(), bytes.to_vec()));
        }
        for member in self.members.iter().filter(|member| is(member, "m3za")) {
            let part = |offset: u64| {
                let bytes = members.get(&format!("{}:{member}@{offset}", self.src));
                bytes.ok_or_else(|| format!("{member} is missing from {}", self.src))
            };
            let list = texts::list(part(0)?).map_err(self.fail(file_name(member)))?;
            let parts = self.parts.iter().filter(|part| part.member == *member);
            for offset in parts.map(|part| part.offset).filter(|&offset| offset > 0) {
                let packed = list.iter().find(|packed| packed.offset == offset);
                let packed = packed.ok_or_else(|| format!("{member} has no text at {offset}"))?;
                let (_, table) =
                    texts::place(&packed.name).ok_or_else(|| unplaced(&packed.name))?;
                let text = packed.unpack(part(offset)?);
                all.push((
                    table.to_owned(),
                    text.map_err(self.fail(file_name(member)))?,
                ));
            }
        }
        Ok(all)
    }

    /// What it has for the folder of the textures of `.mem` files: those of one, or the
    /// paths of those a DLC folder replaces itself.
    fn textures<'a>(&self, members: &'a Members) -> Result<Brought<'a>, String> {
        if let Some(list) = self.of("json", members).next() {
            let (name, bytes) = list?;
            let list = serde_json::from_slice(bytes).map_err(|error| error.to_string());
            let images = self.members.iter().find(|member| is(member, "bin"));
            let images = images.and_then(|member| members.get(&format!("{}:{member}", self.src)));
            let images = images.map_or(&[][..], Vec::as_slice);
            return Ok(Brought::Mem(list.map_err(self.fail(name))?, images));
        }
        if let Some(list) = self.of("m3to", members).next() {
            let (name, bytes) = list?;
            let paths = textures::paths(&config::text(bytes)).map_err(self.fail(name))?;
            return Ok(Brought::Folder(paths));
        }
        let part = { self.parts.iter() }
            .find_map(|part| members.get(&format!("{}:{}@{}", self.src, part.member, part.offset)));
        let paths = shared::listed(part.ok_or("a list of textures is missing")?)?;
        Ok(Brought::Folder(paths))
    }

    /// Whether it brings texts and nothing else.
    fn is_texts(&self) -> bool {
        self.members
            .iter()
            .all(|member| is(member, "xml") || is(member, "m3za"))
    }

    fn fail<'a>(&'a self, member: &'a str) -> impl Fn(String) -> String + 'a {
        move |error| format!("{member} of {}: {error}", self.src)
    }

    /// The DLC folder it comes from, which its record starts with.
    fn dlc(&self) -> &str {
        let record = self.records.first().map_or("", String::as_str);
        record.split_once('/').map_or(record, |(dlc, _)| dlc)
    }
}

fn unplaced(name: &str) -> String {
    format!("{name} does not say which table it is for")
}

type Member<'a> = Result<(&'a str, &'a [u8]), String>;

fn is(path: &str, extension: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, end)| end.eq_ignore_ascii_case(extension))
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The name of the package a path ends with, as the game knows it.
pub fn stem(path: &str) -> &str {
    let file = file_name(path);
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

/// A target after its merges.
pub struct Made {
    pub content: Content,
    /// The game's files it read a part of, or nothing, and what it read of them; the
    /// others it read whole.
    pub partly: Option<Partly>,
}

pub enum Content {
    Whole(Vec<u8>),
    Parts(Parts),
}

/// What a merge read of some of the game's files: with files that say the same of
/// it, it makes the same.
pub struct Partly {
    pub inputs: Vec<String>,
    /// [`Told`], as JSON.
    pub told: String,
}

#[derive(Serialize, Deserialize)]
struct Told {
    target: String,
    said: Said,
}

impl Partly {
    fn new(target: &str, inputs: Vec<String>, said: Option<Said>) -> Option<Self> {
        let target = target.to_owned();
        let told = serde_json::to_string(&Told {
            target,
            said: said?,
        })
        .ok()?;
        Some(Self { inputs, told })
    }
}

/// Whether `inputs`, the files a merge read as `told` says, still say the same.
pub fn same(told: &str, inputs: Vec<(String, Vec<u8>)>) -> Result<bool, String> {
    let Told { target, said } = serde_json::from_str(told).map_err(|error| error.to_string())?;
    let below = below(&target, inputs)?;
    Ok(Types::say_the_same(Rc::new(below), said))
}

/// The packages the game loads before `target`, of its files `inputs`.
fn below(target: &str, inputs: Vec<(String, Vec<u8>)>) -> Result<Vec<Package>, String> {
    let name = stem(target);
    // A DLC's folder gives no package, but lists of textures.
    let before = { inputs.into_iter() }
        .filter(|(path, _)| is(path, "pcc"))
        .take_while(|(path, _)| !stem(path).eq_ignore_ascii_case(name));
    let packages = before.map(|(path, bytes)| Package::read(stem(&path), bytes.into()));
    packages.collect()
}

/// The whole of what [`make`] makes.
pub fn apply(
    effects: &[String],
    prior: Option<&[u8]>,
    inputs: Vec<(String, Vec<u8>)>,
) -> Result<Vec<u8>, String> {
    match make(effects, prior.map(<[u8]>::to_vec), inputs)?.content {
        Content::Whole(bytes) => Ok(bytes),
        Content::Parts(parts) => parts.file(prior.unwrap_or_default()),
    }
}

/// The target after `effects`. `inputs`: the files they name, then the game's, the
/// packages it loads first in that order.
pub fn make(
    effects: &[String],
    prior: Option<Vec<u8>>,
    inputs: Vec<(String, Vec<u8>)>,
) -> Result<Made, String> {
    let read = |effect: &String| serde_json::from_str::<Effect>(effect);
    let effects = effects.iter().map(read).collect::<Result<Vec<_>, _>>();
    let effects = effects.map_err(|error| format!("invalid effect: {error}"))?;
    let target = effects.first().ok_or("no effect to apply")?.target.clone();
    let game = game(&target).ok_or_else(|| format!("{target} is for an unknown game"))?;
    let (game_files, members): (Vec<_>, Vec<_>) = inputs
        .into_iter()
        .partition(|(path, _)| path.starts_with("game:"));
    let members: Members = members.into_iter().collect();
    let file = file_name(&target);
    let names = game_files.iter().map(|(path, _)| path.clone());
    let whole = |bytes| Made {
        content: Content::Whole(bytes),
        partly: None,
    };
    if let Some((_, rest)) = target.split_once("/BioGame/DLC/") {
        let folder = rest.split('/').next().unwrap_or_default();
        if folder == extra::FOLDER {
            let below = names.filter(|path| extra::is_below(game, path)).collect();
            let (made, said) = extra::file(file, parts(game, &effects, &members, game_files)?)?;
            return Ok(Made {
                content: Content::Whole(made),
                partly: Partly::new(&target, below, said),
            });
        }
        if folder == shared::FOLDER.name {
            if !is(file, "btp") {
                return shared::make(game, file).map(whole);
            }
            let mods: Result<Vec<_>, String> = {
                let effects = effects.iter();
                effects.map(|effect| effect.textures(&members)).collect()
            };
            return shared::overrides(game, &mods?).map(whole);
        }
        if is(file, "btp") {
            return overrides(game, folder, &effects, &members).map(whole);
        }
    }
    if is(file, "ini") || is(file, "bin") && !file.starts_with("GlobalShaderCache") {
        return settings(game, file, prior.as_deref(), &effects, &members).map(whole);
    }
    let prior = prior.ok_or_else(|| missing(&target))?;
    if is(file, "pcc") {
        let names = names.collect();
        let (parts, said) = package(&target, prior, &effects, &members, game_files)?;
        return Ok(Made {
            content: Content::Parts(parts),
            partly: Partly::new(&target, names, said),
        });
    }
    let mut shaders = Vec::new();
    for effect in &effects {
        for member in effect.of("m3gs", &members) {
            let (name, bytes) = member?;
            let number = global_shaders::number(name);
            let number =
                number.ok_or_else(|| effect.fail(name)("its name has no number".into()))?;
            shaders.push((number, bytes));
        }
    }
    global_shaders::merge(&prior, &shaders).map(whole)
}

fn game(target: &str) -> Option<Game> {
    let of = |folder| target.contains(folder);
    if of("/ME1/") {
        Some(Game::Le1)
    } else if of("/ME2/") {
        Some(Game::Le2)
    } else {
        of("/ME3/").then_some(Game::Le3)
    }
}

/// Changes one of the game's packages. Returns what was read of those below too; none
/// for all of it.
fn package(
    target: &str,
    prior: Vec<u8>,
    effects: &[Effect],
    members: &Members,
    game_files: Vec<(String, Vec<u8>)>,
) -> Result<(Parts, Option<Said>), String> {
    let (file, name) = (file_name(target), stem(target));
    // Texts point at nothing in the other packages.
    if effects.iter().all(Effect::is_texts) {
        let mut package = Package::read(name, prior.into())?;
        for effect in effects {
            for (table, text) in effect.texts(members)? {
                texts::merge(&mut package, &table, &text).map_err(effect.fail(file))?;
            }
        }
        return Ok((package.parts()?, Types::default().said()));
    }
    let below = below(target, game_files)?;
    let mut to = Target::new(Package::read(name, prior.into())?, Rc::new(below))?;
    for effect in effects {
        for member in effect.of("m3m", members) {
            let (name, bytes) = member?;
            let merge = Merge::read(bytes);
            merge
                .and_then(|merge| to.merge(&merge, file))
                .map_err(effect.fail(name))?;
        }
        for member in effect.of("pmu", members) {
            let (name, bytes) = member?;
            let functions = plots::read(&config::text(bytes));
            functions
                .and_then(|functions| to.plots("BioAutoConditionals", &functions))
                .map_err(effect.fail(name))?;
        }
        for member in effect.of("m3da", members) {
            let (name, bytes) = member?;
            table(&mut to, file, &config::text(bytes), effect, members)
                .map_err(effect.fail(name))?;
        }
        for (table, text) in effect.texts(members)? {
            texts::merge(&mut to.package, &table, &text).map_err(effect.fail(file))?;
        }
    }
    to.write()
}

fn table(
    to: &mut Target,
    file: &str,
    text: &str,
    effect: &Effect,
    members: &Members,
) -> Result<(), String> {
    for part in tables::read(text)? {
        if !part.into.eq_ignore_ascii_case(file) {
            continue;
        }
        let from = effect.of("pcc", members).find_map(|member| match member {
            Ok((name, bytes)) => name.eq_ignore_ascii_case(&part.from).then_some(Ok(bytes)),
            Err(error) => Some(Err(error)),
        });
        let from = from.ok_or_else(|| format!("{} is missing from the mod", part.from))??;
        let from = Package::read(stem(&part.from), from.to_vec().into())?;
        tables::merge(&mut to.package, &to.types, &part, &from)?;
    }
    Ok(())
}

/// Says that the game has no `file`, a path of a root or a name.
fn missing(file: &str) -> String {
    let file = file.strip_prefix("game:").unwrap_or(file);
    format!("{file} is missing from the game")
}

/// Applies config deltas to a file of settings.
fn settings(
    game: Game,
    file: &str,
    prior: Option<&[u8]>,
    effects: &[Effect],
    members: &Members,
) -> Result<Vec<u8>, String> {
    let mut settings = Config::default();
    let first = game == Game::Le1;
    let mut only = None;
    match (game, prior) {
        (Game::Le1, prior) => {
            settings = config::read_bundle(prior.ok_or_else(|| missing(file))?)?;
        }
        (Game::Le2, prior) => {
            only = Some(stem(file));
            let text = prior.map(config::text).unwrap_or_default();
            settings.entry(stem(file)).sections = config::read_ini(&text);
        }
        (Game::Le3, None) => {}
        (Game::Le3, Some(prior)) => {
            settings = config::read_compiled(prior)?;
            config::settle(&mut settings);
        }
    }
    for effect in effects {
        for member in effect.of("m3cd", members) {
            let (name, bytes) = member?;
            config::apply(&mut settings, &config::text(bytes), first, only)
                .map_err(effect.fail(name))?;
        }
    }
    Ok(match game {
        Game::Le1 => config::write_bundle(&settings),
        Game::Le2 => config::write_ini(&settings.entry(stem(file)).sections).into_bytes(),
        Game::Le3 => {
            config::settle(&mut settings);
            config::write_compiled(&settings)
        }
    })
}

/// The file of a DLC's textures that take the place of the game's.
fn overrides(
    game: Game,
    dlc: &str,
    effects: &[Effect],
    members: &Members,
) -> Result<Vec<u8>, String> {
    let mut manifests = Vec::new();
    let mut packages = HashMap::new();
    for effect in effects {
        for member in effect.of("m3to", members) {
            let (name, bytes) = member?;
            manifests.push((name.to_lowercase(), config::text(bytes)));
        }
        for member in effect.of("pcc", members) {
            let (name, bytes) = member?;
            packages.insert(name.to_lowercase(), bytes);
        }
    }
    manifests.sort();
    let manifests: Vec<String> = manifests.into_iter().map(|(_, text)| text).collect();
    textures::combine(game, dlc, &manifests, &|name| {
        let bytes = packages.get(&name.to_lowercase());
        let bytes = bytes.ok_or_else(|| format!("{name} is missing from the mod"))?;
        Package::read(stem(name), bytes.to_vec().into())
    })
}

/// What a file of the folder Mod Manager makes comes from: the last DLC
/// first, each one's files in their order.
fn parts(
    game: Game,
    effects: &[Effect],
    members: &Members,
    game_files: Vec<(String, Vec<u8>)>,
) -> Result<extra::Parts, String> {
    let mut groups: Vec<Vec<&Effect>> = Vec::new();
    for effect in effects {
        match groups.last_mut() {
            Some(group) if group[0].dlc() == effect.dlc() => group.push(effect),
            _ => groups.push(vec![effect]),
        }
    }
    let mut parts = extra::Parts {
        game,
        outfits: Vec::new(),
        emails: Vec::new(),
        inputs: game_files
            .into_iter()
            .map(|(path, bytes)| (path.to_lowercase(), bytes))
            .collect(),
    };
    for effect in groups.into_iter().rev().flatten() {
        let images = effect.of("pcc", members).next().transpose()?;
        let manifest = |bytes: &[u8]| Manifest {
            dlc: effect.dlc().to_owned(),
            text: config::text(bytes),
            images: images.map(|(_, bytes)| bytes.to_vec()),
        };
        for member in effect.of("sqm", members) {
            parts.outfits.push(manifest(member?.1));
        }
        for member in effect.of("emm", members) {
            parts.emails.push(manifest(member?.1));
        }
    }
    Ok(parts)
}
