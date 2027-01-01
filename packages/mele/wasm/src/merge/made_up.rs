//! Made-up games and mods, close to the real ones in number and size, to time
//! umodm on (`umodm-bench`, in umodm's repo). Every byte is invented.
//!
//! ```sh
//! MADE_UP=/tmp/made-up cargo test --release -p umodm-package-mele -- --ignored made_up
//! ```
//!
//! writes the games in `/tmp/made-up/game` and the mods in `/tmp/made-up/mods`,
//! 5 GB in all. `MADE_UP_MODS` is how many mods, 200 when left out, and
//! `MADE_UP_SCALE` a factor on every size.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::object::List;
use super::package::{Export, Game, Name, Package};
use super::port::class_import;
use super::props::Value;
use super::script::{Compiler, object_class};
use super::tests::{empty, merge_with};

const MB: usize = 1 << 20;
/// How many objects each package has at least: mods change these.
const OBJECTS: usize = 300;

/// The same numbers on every machine.
struct Dice(u64);

impl Dice {
    fn new(seed: &str) -> Self {
        let hash = |hash: u64, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3);
        Self(seed.bytes().fold(0xCBF2_9CE4_8422_2325, hash) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, end: usize) -> usize {
        ((self.next() >> 32) as usize) % end
    }

    /// Bytes that pack to about half their size: noise of few symbols, parts
    /// that come back, and plain noise.
    fn data(&mut self, size: usize) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::with_capacity(size + 64);
        while out.len() < size {
            let run = 64 + self.below(1024);
            match self.below(4) {
                0 if out.len() > 4096 => {
                    let from = out.len() - 1024 - self.below(out.len().min(60_000) - 1024);
                    out.extend_from_within(from..(from + run).min(out.len()));
                }
                kind => {
                    let mask = if kind == 1 { !0 } else { 0x1F1F_1F1F_1F1F_1F1F };
                    let words = (0..run.div_ceil(8)).map(|_| self.next() & mask);
                    out.extend(words.flat_map(u64::to_le_bytes));
                }
            }
        }
        out.truncate(size);
        out
    }
}

/// One of the made-up packages of a game.
struct Plan {
    game: Game,
    file: String,
    /// About how large it is once packed.
    size: usize,
}

fn folder(game: Game) -> &'static str {
    match game {
        Game::Le1 => "ME1",
        Game::Le2 => "ME2",
        Game::Le3 => "ME3",
    }
}

fn languages(game: Game) -> &'static [&'static str] {
    match game {
        Game::Le1 => &[
            "INT", "ES", "FE", "FR", "GE", "IE", "JA", "PL", "PLPC", "RU",
        ],
        Game::Le2 => &["INT", "ESN", "FRA", "JPN", "RUS"],
        Game::Le3 => &[],
    }
}

/// The packages the others point at, in the order they load, with how many
/// classes each has and its size.
fn loaded(game: Game) -> Vec<(&'static str, usize, usize)> {
    match game {
        Game::Le1 => vec![
            ("Core", 20, 0),
            ("Engine", 500, 10 * MB),
            ("GFxUI", 30, MB),
            ("PlotManagerMap", 10, MB / 4),
            ("SFXOnlineFoundation", 20, MB / 8),
            ("SFXGame", 700, 6 * MB),
        ],
        Game::Le2 => vec![
            ("Core", 20, 0),
            ("Engine", 500, 5 * MB),
            ("GFxUI", 30, MB),
            ("WwiseAudio", 10, MB / 4),
            ("SFXOnlineFoundation", 20, MB / 8),
            ("PlotManagerMap", 10, MB / 4),
            ("SFXGame", 700, 8 * MB),
        ],
        Game::Le3 => vec![
            ("Core", 20, 0),
            ("Engine", 600, 8 * MB),
            ("GameFramework", 40, MB / 2),
            ("GFxUI", 30, MB),
            ("WwiseAudio", 10, MB / 4),
            ("SFXOnlineFoundation", 20, MB / 8),
            ("SFXGame", 1200, 14 * MB),
        ],
    }
}

/// The packages that hold objects alone.
fn others(game: Game) -> Vec<Plan> {
    let startup = match game {
        Game::Le1 => 45,
        Game::Le2 => 66,
        Game::Le3 => 70,
    };
    let localized = languages(game).iter().map(|tag| format!("Startup_{tag}"));
    let mut files: Vec<(String, usize)> = localized.map(|file| (file, startup * MB)).collect();
    if game == Game::Le3 {
        files.push(("Startup".into(), startup * MB));
        files.push(("BIO_COMMON".into(), 9 * MB));
    }
    let mut dice = Dice::new(folder(game));
    let levels = if game == Game::Le3 { 40 } else { 15 };
    files.extend((0..levels).map(|i| (format!("BioD_Lvl{i:03}"), (4 + dice.below(16)) * MB)));
    let plan = |(file, size)| Plan { game, file, size };
    files.into_iter().map(plan).collect()
}

/// A class with its variables and functions, as a script. It has no operators:
/// those are functions of the engine's own `Object`.
fn script(file: &str, index: usize, base: &str) -> String {
    format!(
        "class {file}Thing{index} extends {base};
        struct Part{index} {{ var int Size; var float Weight; }};
        var int Speed{index}; var float Range{index}; var string Label{index};
        var array<Part{index}> Parts{index}; var bool On{index};
        function int Count{index}(int A, float B) {{
            local int I;
            I = A;
            if (On{index}) {{ Speed{index} = I; Range{index} = B; return I; }}
            return Speed{index};
        }}
        function string Name{index}(int A) {{
            if (On{index}) {{ return Label{index}; }}
            return \"none\";
        }}
        function Tick{index}(float Delta) {{
            Range{index} = Delta;
            On{index} = true;
            Speed{index} = Count{index}(3, Delta);
        }}"
    )
}

/// Adds the object `Object_<number>`, with properties and `after` them.
fn object(package: &mut Package, class: i32, number: i32, after: &[u8]) -> usize {
    let mut data = vec![0; 4];
    let mut list = List::default();
    list.set(package, "Speed1", Value::Int(number));
    list.set(package, "Range1", Value::Float(1.0));
    list.set(package, "Label1", Value::Str(format!("Object {number}")));
    list.write(package, &mut data);
    data.extend(after);
    let size = data.len();
    let mut export = Export::new(class, 0, 0, 0, data);
    export.name = package.put_name(&Name::new("Object", number + 1));
    package.add_export(export);
    size
}

/// A package a merge file brings, with `Object_<number>` in it.
fn asset(game: Game, number: usize, after: &[u8]) -> Vec<u8> {
    let mut package = empty(game, "MadeUp");
    let class = class_import(&mut package, "SFXGame", "SFXGameThing1");
    object(&mut package, class, number as i32, after);
    package.write().unwrap()
}

/// Adds objects with properties, and data after them, up to `size` packed.
fn fill(package: &mut Package, plan: &Plan, scale: f64) {
    let mut dice = Dice::new(&format!("{}{}", folder(plan.game), plan.file));
    let class = class_import(package, "SFXGame", "SFXGameThing1");
    let mut left = (plan.size as f64 * scale * 2.0) as usize;
    let mut index = 0;
    while left > 0 || index < OBJECTS as i32 {
        // Most objects are small, and a few hold most of the bytes.
        let size = match dice.below(20) {
            _ if left == 0 => 100,
            0 => 100_000 + dice.below(500_000),
            1..5 => 5_000 + dice.below(40_000),
            _ => 100 + dice.below(2_000),
        };
        let after = dice.data(size);
        left = left.saturating_sub(object(package, class, index, &after));
        index += 1;
    }
}

/// Makes the packages with classes of one game, and writes them.
fn base(game: Game, dir: &Path, scale: f64) {
    let mut below: Vec<Package> = Vec::new();
    for (file, classes, size) in loaded(game) {
        let mut package = empty(game, file);
        if below.is_empty() {
            object_class(&mut package);
        }
        let mut compiler = Compiler::new(&below, &package).unwrap();
        for index in 0..classes {
            // Each extends one of the package before, or of its own.
            let base = match index {
                0 if below.len() < 2 => "Object".to_owned(),
                0 => "EngineThing0".to_owned(),
                _ => format!("{file}Thing{}", (index - 1) / 4),
            };
            let name = format!("{file}Thing{index}");
            let text = script(file, index, &base);
            let made = compiler.class(&mut package, &below, 0, None, &name, &text);
            made.unwrap_or_else(|error| panic!("{name}: {error}"));
        }
        let plan = Plan {
            game,
            file: file.to_owned(),
            size,
        };
        fill(&mut package, &plan, scale);
        let bytes = package.write().unwrap();
        fs::write(dir.join(format!("{file}.pcc")), &bytes).unwrap();
        below.push(Package::read(file, bytes.into()).unwrap());
    }
}

fn cooked(root: &Path, game: Game) -> PathBuf {
    let dir = root.join(format!(
        "game/Game/{}/BioGame/CookedPCConsole",
        folder(game)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Changes to the object `number`: another takes its place, of the package `from`.
fn replaced(number: usize, from: &str) -> String {
    format!(
        r#"{{"entryname":"Object_{number}","assetupdate":{{"assetname":"{from}",
        "entryname":"Object_{number}"}}}}"#
    )
}

/// What a mod changes in the package `file`: a few objects' properties, and
/// for scripts functions of classes, with `between` them if any.
fn changes(file: &str, dice: &mut Dice, scripts: bool, between: Option<String>) -> String {
    let mut all: Vec<String> = (0..2 + dice.below(4))
        .map(|_| {
            format!(
                r#"{{"entryname":"Object_{}","propertyupdates":[{{"propertyname":"Speed1",
                "propertytype":"IntProperty","propertyvalue":"{}"}},{{"propertyname":"Label1",
                "propertytype":"StrProperty","propertyvalue":"changed {}"}}]}}"#,
                dice.below(OBJECTS),
                dice.below(1000),
                dice.below(1000)
            )
        })
        .collect();
    let mut script = || {
        let class = dice.below(400);
        format!(
            r#"{{"entryname":"{file}Thing{class}.Name{class}","scriptupdate":{{"scripttext":
            "function string Name{class}(int A) {{ if (On{class}) {{ return \"other {}\"; }} return Label{class}; }}"}}}}"#,
            dice.below(100)
        )
    };
    if scripts {
        all.push(script());
    }
    // An object between two scripts, as in many real mods.
    if let Some(between) = between {
        all.push(between);
        all.push(script());
    }
    format!(r#""changes":[{}]"#, all.join(","))
}

/// A mod: a DLC folder with files of its own and settings, and a merge file.
fn a_mod(root: &Path, number: usize, scale: f64) {
    let game = [Game::Le1, Game::Le2, Game::Le3][number % 3];
    let mut dice = Dice::new(&format!("mod {number}"));
    let short = &folder(game)[2..];
    let dir = root.join(format!("mods/made-up-{number:03}"));
    let dlc = format!("DLC_MOD_MadeUp{number:03}");
    let inside = dir.join(&dlc).join("CookedPCConsole");
    fs::create_dir_all(&inside).unwrap();
    fs::create_dir_all(dir.join("MergeMods")).unwrap();
    for i in 0..10 {
        let size = if i == 0 {
            8 * MB
        } else {
            MB / 4 + dice.below(MB / 2)
        };
        let bytes = dice.data((size as f64 * scale) as usize);
        fs::write(inside.join(format!("MadeUp{number:03}_{i}.pcc")), bytes).unwrap();
    }
    let priority = 3000 + number;
    if game == Game::Le1 {
        let mount = format!("[ME1DLCMOUNT]\nModName={dlc}\nModMount={priority}\n");
        fs::write(dir.join(&dlc).join("AutoLoad.ini"), mount).unwrap();
    } else {
        let mut mount = vec![0; 108];
        mount[..4].copy_from_slice(&1_i32.to_le_bytes());
        mount[16..20].copy_from_slice(&(priority as i32).to_le_bytes());
        fs::write(inside.join("Mount.dlc"), mount).unwrap();
    }
    if game == Game::Le3 {
        let text = format!("[BIOUI.ini SFXGame.MadeUp]\n+Colour=red{number}\n");
        fs::write(inside.join("ConfigDelta-MadeUp.m3cd"), text).unwrap();
    }
    let mut files = Vec::new();
    let mut assets = Vec::new();
    let mut change = |file: &str, all: bool, scripts: bool, dice: &mut Dice, between| {
        let changes = changes(file.split('_').next().unwrap(), dice, scripts, between);
        let all = if all {
            r#""applytoalllocalizations":true,"#
        } else {
            ""
        };
        files.push(format!(r#"{{"filename":"{file}.pcc",{all}{changes}}}"#));
    };
    if dice.below(2) == 0 {
        let scripts = dice.below(2) == 0;
        let between = (scripts && dice.below(2) == 0).then(|| {
            let (object, size) = (dice.below(OBJECTS), 2_000 + dice.below(20_000));
            assets.push(("Small.pcc", asset(game, object, &dice.data(size))));
            replaced(object, "Small.pcc")
        });
        change("SFXGame", false, scripts, &mut dice, between);
    }
    if dice.below(6) == 0 {
        change("Engine", false, false, &mut dice, None);
    }
    match (game, dice.below(5)) {
        (Game::Le3, 0) => change("Startup", false, false, &mut dice, None),
        (Game::Le3, 1) => change("BIO_COMMON", false, false, &mut dice, None),
        (Game::Le1 | Game::Le2, 0) => change("Startup_INT", true, false, &mut dice, None),
        _ => {}
    }
    let levels = if game == Game::Le3 { 40 } else { 15 };
    let first = dice.below(levels);
    for level in [first, (first + 1 + dice.below(levels - 1)) % levels] {
        change(
            &format!("BioD_Lvl{level:03}"),
            false,
            false,
            &mut dice,
            None,
        );
    }
    // One mod in fifteen brings new screens, for every language.
    if number % 15 == 1 {
        let object = dice.below(OBJECTS);
        let size = (16 * MB) as f64 * scale;
        assets.push(("Large.pcc", asset(game, object, &dice.data(size as usize))));
        files.push(format!(
            r#"{{"filename":"Startup_INT.pcc","applytoalllocalizations":true,"changes":[{}]}}"#,
            replaced(object, "Large.pcc")
        ));
    }
    let manifest = format!(r#"{{"game":"LE{short}","files":[{}]}}"#, files.join(","));
    fs::write(
        dir.join("MergeMods/MadeUp.m3m"),
        merge_with(&manifest, &assets),
    )
    .unwrap();
    let ini = format!(
        "[ModManager]\ncmmver = 8.0\n\n[ModInfo]\ngame = LE{short}\nmodname = Made Up {number:03}\n\
         moddev = umodm\nmoddesc = A made-up mod.\nmodver = 1.0\n\n\
         [CUSTOMDLC]\nsourcedirs = {dlc}\ndestdirs = {dlc}\n\n[BASEGAME]\nmergemods = MadeUp.m3m\n"
    );
    fs::write(dir.join("moddesc.ini"), ini).unwrap();
}

/// Runs `work` on each of `items`, on every core.
fn all<T: Send>(items: Vec<T>, work: impl Fn(T) + Sync) {
    let items = Mutex::new(items);
    let next = || items.lock().unwrap().pop();
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().unwrap().get() {
            scope.spawn(|| {
                while let Some(item) = next() {
                    work(item);
                }
            });
        }
    });
}

#[test]
#[ignore = "writes gigabytes where MADE_UP says"]
fn made_up_games() {
    let root = PathBuf::from(std::env::var("MADE_UP").expect("MADE_UP names a folder"));
    let number = |name: &str| std::env::var(name).ok().and_then(|text| text.parse().ok());
    let mods = number("MADE_UP_MODS").unwrap_or(200.0) as usize;
    let scale = number("MADE_UP_SCALE").unwrap_or(1.0);
    let games = [Game::Le1, Game::Le2, Game::Le3];
    all(games.to_vec(), |game| {
        base(game, &cooked(&root, game), scale)
    });
    let plans = games.into_iter().flat_map(others).collect();
    all(plans, |plan| {
        let mut package = empty(plan.game, &plan.file);
        fill(&mut package, &plan, scale);
        let path = cooked(&root, plan.game).join(format!("{}.pcc", plan.file));
        fs::write(path, package.write().unwrap()).unwrap();
    });
    let launcher = root.join("game/Game/Launcher");
    fs::create_dir_all(&launcher).unwrap();
    fs::write(launcher.join("MassEffectLauncher.exe"), b"made up").unwrap();
    all((0..mods).collect(), |number| a_mod(&root, number, scale));
}
