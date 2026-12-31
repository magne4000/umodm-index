//! `.sqm`: outfits for the squad of the second and the third game. Each gets
//! a condition that loads its packages, a place in the squad's menu, and in
//! the second game its images there.

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;

use super::config::Section;
use super::object::{self, Body, List};
use super::package::{Game, Name, Package, put};
use super::port::Port;
use super::props::Value;
use super::types::Types;

#[derive(Deserialize)]
struct Manifest {
    game: String,
    #[serde(default)]
    outfits: Vec<Entry>,
}

/// An outfit as a mod's file has it.
#[derive(Deserialize)]
struct Entry {
    henchname: String,
    henchpackage: String,
    highlightimage: Option<String>,
    availableimage: Option<String>,
    silhouetteimage: Option<String>,
    #[serde(default)]
    descriptiontext0: i32,
    #[serde(default)]
    customtoken0: i32,
    plotflag: Option<i32>,
}

pub struct Outfit {
    entry: Entry,
    /// The DLC folder that brings it.
    dlc: String,
    /// The number of the condition that holds while it is worn.
    pub condition: i32,
    /// What the squad's menu knows it by.
    menu: i32,
}

/// The packages the outfits of a mod's file lie in, without extension.
pub fn packages(text: &str) -> Result<Vec<String>, String> {
    let manifest = read(text)?;
    let game = Game::parse(&manifest.game);
    let packages = manifest.outfits.into_iter().flat_map(|outfit| {
        let outside = (game == Some(Game::Le3)).then(|| format!("{}_Explore", outfit.henchpackage));
        [Some(outfit.henchpackage), outside]
    });
    Ok(packages.flatten().collect())
}

fn read(text: &str) -> Result<Manifest, String> {
    serde_json::from_str(&super::tables::strict(text))
        .map_err(|error| format!("it is invalid JSON: {error}"))
}

/// The plot number that says what a member of the squad wears, and in the
/// second game, how many outfits the game itself has.
fn member(game: Game, name: &str) -> Option<(i32, i32)> {
    const SECOND: [(&str, i32, i32); 12] = [
        ("Vixen", 312, 3),
        ("Leading", 313, 2),
        ("Convict", 314, 3),
        ("Geth", 315, 2),
        ("Thief", 317, 2),
        ("Garrus", 318, 3),
        ("Assassin", 319, 3),
        ("Tali", 320, 3),
        ("Professor", 321, 2),
        ("Grunt", 322, 3),
        ("Mystic", 323, 2),
        ("Veteran", 324, 2),
    ];
    const THIRD: [(&str, i32, i32); 8] = [
        ("Liara", 10152, 0),
        ("Kaidan", 10153, 0),
        ("Ashley", 10154, 0),
        ("Garrus", 10155, 0),
        ("EDI", 10156, 0),
        ("Prothean", 10157, 0),
        ("Marine", 10158, 0),
        ("Tali", 10214, 0),
    ];
    let known: &[_] = if game == Game::Le3 { &THIRD } else { &SECOND };
    known
        .iter()
        .find(|(known, ..)| *known == name)
        .map(|&(_, plot, own)| (plot, own))
}

impl Outfit {
    fn plot(&self, game: Game) -> i32 {
        member(game, &self.entry.henchname).map_or(0, |(plot, _)| plot)
    }
}

/// The outfits of every mod: each file's text with its DLC folder and, in
/// the second game, its package of images. `condition`: the first number to
/// take.
pub fn outfits(
    game: Game,
    files: &[(String, &str, Option<&Package>)],
    mut condition: i32,
) -> Result<Vec<Outfit>, String> {
    let mut outfits: Vec<Outfit> = Vec::new();
    for (text, dlc, images) in files {
        let fail = |error: String| format!("the squad outfits of {dlc}: {error}");
        let manifest = read(text).map_err(fail)?;
        if Game::parse(&manifest.game) != Some(game) {
            return Err(fail(format!(
                "they are for {}, another game",
                manifest.game
            )));
        }
        for entry in manifest.outfits {
            let name = &entry.henchname;
            let (_, own) = member(game, name)
                .ok_or_else(|| fail(format!("no member of the squad is named {name}")))?;
            condition += 1;
            let mut menu = 255 + outfits.len() as i32;
            if game == Game::Le2 {
                let before = outfits
                    .iter()
                    .filter(|other| other.entry.henchname == *name);
                menu = own + before.count() as i32;
                // Mod Manager too leaves out one whose images are missing.
                let has = |image: &Option<String>| {
                    let image = image.as_deref().unwrap_or_default();
                    images.is_some_and(|images| images.find_export(image).is_some())
                };
                if !has(&entry.availableimage) || !has(&entry.highlightimage) {
                    continue;
                }
                if menu > 31 {
                    return Err(fail(format!(
                        "the game has no room for more outfits of {name}"
                    )));
                }
            }
            outfits.push(Outfit {
                entry,
                dlc: (*dlc).to_owned(),
                condition: condition - 1,
                menu,
            });
        }
    }
    // Each member's together, as Mod Manager has them.
    let mut members: Vec<String> = Vec::new();
    outfits.sort_by_cached_key(
        |Outfit {
             entry: Entry {
                 henchname: name, ..
             },
             ..
         }| {
            members
                .iter()
                .position(|known| known == name)
                .unwrap_or_else(|| {
                    members.push(name.clone());
                    members.len() - 1
                })
        },
    );
    Ok(outfits)
}

/// The package that loads the squad's outfits in the second game's last
/// mission.
pub const LAST_MISSION: &str = "BioP_EndGm_StuntHench.pcc";

/// The names `outfit`'s package goes by in one place, and what is loaded in
/// its member's place there.
fn chunks(outfit: &Outfit, last_mission: bool, outside: bool) -> (String, String) {
    let Entry {
        henchname: name,
        henchpackage: package,
        ..
    } = &outfit.entry;
    if last_mission {
        let rest = package.get(5..).unwrap_or_default();
        return (format!("BioH_END_{rest}"), format!("BioH_END_{name}"));
    }
    let end = if outside { "_Explore" } else { "" };
    (format!("{package}{end}"), format!("BioH_{name}{end}"))
}

fn streaming(package: &Package) -> Result<(i32, List), String> {
    let info = (1..=package.exports.len() as i32)
        .find(|&index| package.class_name(index) == "BioWorldInfo")
        .ok_or("it holds no world")?;
    Ok((info, object::Object::open(package, info)?.list))
}

/// How many outfits the package has for each member already, by the name of
/// what is loaded in the member's place.
fn known(package: &Package) -> Result<HashMap<String, i32>, String> {
    let (_, list) = streaming(package)?;
    let known = list.items("PlotStreaming").iter().filter_map(|chunk| {
        let name = chunk.name(package, "VirtualChunkName")?.to_string();
        Some((name.to_lowercase(), chunk.items("Elements").len() as i32))
    });
    Ok(known.collect())
}

/// Adds the outfits to a package that streams the squad's packages in.
pub fn stream(package: &mut Package, outfits: &[Outfit], last_mission: bool) -> Result<(), String> {
    let level = (1..=package.exports.len() as i32)
        .find(|&index| package.class_name(index) == "LevelStreamingKismet")
        .ok_or("it streams no level")?;
    let third = package.game == Game::Le3;
    let places: &[bool] = if third { &[false, true] } else { &[false] };
    for outfit in outfits {
        for &outside in places {
            let (chunk, _) = chunks(outfit, last_mission, outside);
            let added = object::copy(package, level)?;
            object::set(
                package,
                added,
                "PackageName",
                Value::Name(Name::parse(&chunk)),
            )?;
        }
    }
    let levels: Vec<i32> = (1..=package.exports.len() as i32)
        .filter(|&index| package.class_name(index) == "LevelStreamingKismet")
        .collect();
    let (info, _) = streaming(package)?;
    object::change(package, info, |package, list| {
        list.set_objects(package, "StreamingLevels", &levels);
        for outfit in outfits {
            for &outside in places {
                let (chunk, place) = chunks(outfit, last_mission, outside);
                let mut element = List::default();
                element.set(package, "ChunkName", Value::Name(Name::parse(&chunk)));
                element.set(package, "Conditional", Value::Int(outfit.condition));
                element.set(package, "bFallback", Value::Bool(false));
                let all = list
                    .items_mut("PlotStreaming")
                    .ok_or("it streams no plot")?;
                let of = all.iter_mut().find(|chunk| {
                    let name = chunk.name(package, "VirtualChunkName");
                    name.is_some_and(|name| name.to_string().eq_ignore_ascii_case(&place))
                });
                if let Some(elements) = of.and_then(|of| of.items_mut("Elements")) {
                    elements.push(element);
                }
            }
        }
        Ok(())
    })
}

/// What the plot number of each outfit's member is while it is worn: its
/// place among those the packages stream, in the last place that has the
/// member. `last_mission`: the second game's other package.
fn worn(
    global: &Package,
    last_mission: Option<&Package>,
    outfits: &[Outfit],
) -> Result<Vec<i32>, String> {
    let own = known(global)?;
    let last = last_mission.map(known).transpose()?;
    let mut worn = Vec::with_capacity(outfits.len());
    let mut before: HashMap<&str, i32> = HashMap::new();
    for outfit in outfits {
        let mut place = own.get(&chunks(outfit, false, false).1.to_lowercase());
        if global.game == Game::Le3 {
            place = own
                .get(&chunks(outfit, false, true).1.to_lowercase())
                .or(place);
        }
        if let Some(last) = &last {
            place = last
                .get(&chunks(outfit, true, false).1.to_lowercase())
                .or(place);
        }
        let before = before.entry(&outfit.entry.henchname).or_default();
        worn.push(place.map_or(0, |place| place + *before));
        *before += 1;
    }
    Ok(worn)
}

/// The third game's file of conditions.
pub fn conditions(global: &Package, outfits: &[Outfit]) -> Result<Vec<u8>, String> {
    let count = outfits.len();
    let mut out = b"DNOC".to_vec();
    put(&mut out, 1);
    for _ in 0..2 {
        out.extend((count as u16).to_le_bytes());
    }
    const SIZE: usize = 18;
    for (at, outfit) in outfits.iter().enumerate() {
        put(&mut out, outfit.condition);
        put(&mut out, (12 + count * 8 + at * SIZE) as i32);
    }
    for (outfit, worn) in outfits.iter().zip(worn(global, None, outfits)?) {
        // `plot.ints[…] == …`
        out.extend([0x50, 7, 2, 0, 4, 0, 9, 0, 0x61]);
        put(&mut out, outfit.plot(Game::Le3));
        out.push(0x11);
        put(&mut out, worn);
    }
    Ok(out)
}

/// The second game's conditions, as functions.
pub fn functions(
    global: &Package,
    last_mission: &Package,
    outfits: &[Outfit],
) -> Result<Vec<(String, String)>, String> {
    let worn = worn(global, Some(last_mission), outfits)?;
    let functions = outfits.iter().zip(worn).map(|(outfit, worn)| {
        let name = format!("F{}", outfit.condition);
        let text = format!(
            "public function bool {name}(BioWorldInfo bioWorld, int Argument) {{ \
             local BioGlobalVariableTable gv; gv = bioWorld.GetGlobalVariables(); \
             return gv.GetInt({}) == {worn}; }}",
            outfit.plot(Game::Le2),
        );
        (name, text)
    });
    Ok(functions.collect())
}

/// The second game's menu: `BIOUI.ini`, `[SFXGame.BioSFHandler_PartySelection]`.
pub fn menu_second(outfits: &[Outfit]) -> impl Iterator<Item = String> {
    outfits.iter().map(|outfit| {
        format!(
            "(Tag=hench_{},AddAppearance={},PlotFlag={})",
            outfit.entry.henchname.to_lowercase(),
            outfit.menu,
            outfit.entry.plotflag.unwrap_or(-1)
        )
    })
}

/// The third game's menu: `BioUI`, `[sfxgame.sfxguidata_teamselect]`; and
/// where its images are, `BioEngine`, `[sfxgame.sfxengine]`.
pub fn menu_third(
    global: &Package,
    outfits: &[Outfit],
    menu: &mut Section,
    engine: &mut Section,
) -> Result<(), String> {
    use super::config::{Action::Unique, Value};
    for (outfit, worn) in outfits.iter().zip(worn(global, None, outfits)?) {
        let Entry {
            henchname: name, ..
        } = &outfit.entry;
        let image = |image: &Option<String>| image.clone().unwrap_or_default();
        let available = image(&outfit.entry.availableimage);
        let highlight = image(&outfit.entry.highlightimage);
        let text = format!(
            "(AppearanceId={},MemberAppearanceValue={worn},MemberTag=hench_{},\
             MemberAppearancePlotLabel=Appearance{name},HighlightImage=\"{highlight}\",\
             AvailableImage=\"{available}\",DeadImage=\"GUI_Henchmen_Images.PlaceHolder\",\
             SilhouetteImage=\"{}\",DescriptionText[0]={},CustomToken0[0]={})",
            outfit.menu,
            name.to_lowercase(),
            image(&outfit.entry.silhouetteimage),
            outfit.entry.descriptiontext0,
            outfit.entry.customtoken0,
        );
        menu.entry("selectappearances").push(Value {
            action: Unique,
            text,
        });
        for image in [available, highlight] {
            let text = format!(
                "(ObjectName=\"{image}\",SeekFreePackageName=\"SFXHenchImages_{}\")",
                outfit.dlc
            );
            engine.entry("dynamicloadmapping").push(Value {
                action: Unique,
                text,
            });
        }
    }
    Ok(())
}

/// The number the menu's film knows a member's image by.
fn sprite(outfit: &Outfit) -> i32 {
    const FIRST: [(&str, i32); 12] = [
        ("Vixen", 1500),
        ("Garrus", 2000),
        ("Mystic", 2500),
        ("Grunt", 3000),
        ("Leading", 3500),
        ("Tali", 4000),
        ("Convict", 4500),
        ("Geth", 5000),
        ("Thief", 5500),
        ("Assassin", 6000),
        ("Professor", 6500),
        ("Veteran", 7000),
    ];
    let first = FIRST
        .iter()
        .find(|(name, _)| *name == outfit.entry.henchname);
    first.map_or(7500, |&(_, first)| first) + (outfit.menu + 1) * 10 + 1
}

/// Puts the menu's film that has room for more outfits in a package of the
/// second game, with the outfits' images. `images`: each DLC's.
pub fn film(
    package: &mut Package,
    film: &[u8],
    outfits: &[Outfit],
    images: &BTreeMap<String, Package>,
) -> Result<(), String> {
    const FILM: &str = "GUI_SF_TeamSelect.TeamSelect";
    let menu = package.find_export(FILM).ok_or("it holds no squad menu")?;
    let like = package.find_export("GUI_SF_TeamSelect.TeamSelect_I1");
    let like = like.ok_or("its squad menu holds no image")?;
    let types = Types::default();
    let mut added = Vec::new();
    for outfit in outfits {
        let from = images.get(&outfit.dlc).ok_or("no images are given")?;
        let entry = &outfit.entry;
        for (image, glow) in [(&entry.availableimage, 0), (&entry.highlightimage, 3)] {
            let image = image.as_deref().unwrap_or_default();
            let source = from
                .find_export(image)
                .ok_or_else(|| format!("no {image} is given"))?;
            let name = format!("TeamSelect_I{:X}", sprite(outfit) + glow);
            let copy = object::copy(package, like)?;
            let (outer, name) = (package.outer(copy), package.put_name(&Name::new(&name, 0)));
            package.place(copy, outer, name);
            Port::replace(from, package, &types, source, copy)?;
            added.push(copy);
        }
    }
    object::change(package, menu, |package, list| {
        let mut data = (film.len() as i32).to_le_bytes().to_vec();
        data.extend(film);
        list.set_array(package, "RawData", Body::Bytes(data));
        let mut references = list.objects("References");
        references.extend(added);
        list.set_objects(package, "References", &references);
        Ok(())
    })
}

/// Has the mission of Zaeed's loyalty wait for his package by the name it has
/// for every outfit.
pub fn wait_for_any(package: &mut Package) -> Result<(), String> {
    const WAIT: &str = "TheWorld.PersistentLevel.Main_Sequence.Level_Startup.\
                        SeqAct_WaitForLevelsVisible_0";
    let wait = package.find_export(WAIT).ok_or("it waits for no level")?;
    object::change(package, wait, |package, list| {
        let mut names = list.bytes("LevelNames").unwrap_or_default().to_vec();
        if names.len() < 12 {
            return Err("it waits for no level".into());
        }
        let name = package.put_name(&Name::new("BioH_Veteran", 0));
        for (at, part) in [4, 8].into_iter().zip(name) {
            names[at..at + 4].copy_from_slice(&part.to_le_bytes());
        }
        list.set_array(package, "LevelNames", Body::Bytes(names));
        Ok(())
    })
}
