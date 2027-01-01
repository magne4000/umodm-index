//! The lists ME3Tweaks Mod Manager installs at once, its `.biq2` install groups: the mods
//! of one game in their order, what was picked in each, and the plugins beside them.

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::asi::{Plugin, plugin};
use crate::compile::{By, Bytes, Choice, NO, compile, file_name, option_keys};
use crate::ini::Ini;
use crate::merges::Starts;
use crate::mount::Game;
use crate::several;

/// A list, as its file has it.
#[derive(Deserialize)]
struct Group {
    game: String,
    #[serde(default)]
    queuename: String,
    #[serde(default)]
    mods: Vec<Json>,
    #[serde(default)]
    asimods: Vec<Asi>,
    #[serde(default)]
    texturemodfiles: Vec<Json>,
}

#[derive(Deserialize)]
struct Asi {
    updategroup: u32,
    #[serde(default)]
    version: u32,
}

/// A mod of a list.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Listed {
    modname: Option<String>,
    moddescpath: Option<String>,
    downloadlink: Option<String>,
    nexusdomain: Option<String>,
    nexusmodid: Option<u32>,
    nexusfileid: Option<u32>,
    moddeschash: Option<String>,
    haschosenoptions: bool,
    allchosenoptions: Option<Vec<String>>,
}

/// What umodm takes of a list (PLUGINS.md §7.1 *Lists of mods*).
#[derive(Debug, Serialize)]
pub struct List {
    name: String,
    mods: Vec<Entry>,
    left: Vec<String>,
}

#[derive(Debug, Serialize)]
struct Entry {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    own: Option<Own>,
}

/// What answers the choices of a mod later.
#[derive(Debug, Serialize, Deserialize)]
struct Own {
    game: String,
    name: String,
    /// The MD5 of its `moddesc.ini`.
    moddesc: String,
    /// The key of every option it has on; none when nobody was asked.
    picked: Option<Vec<String>>,
}

#[derive(Debug, Default, Serialize)]
pub struct Answers {
    choices: BTreeMap<String, String>,
    unknown: Vec<String>,
}

impl Listed {
    /// Where its file is, else its page.
    fn from(&self) -> Option<String> {
        if let Some(link) = self.downloadlink.as_deref().map(str::trim)
            && !link.is_empty()
        {
            return Some(link.to_owned());
        }
        let domain = self
            .nexusdomain
            .as_deref()
            .filter(|domain| !domain.is_empty());
        let domain = domain.unwrap_or("masseffectlegendaryedition");
        let page = self.nexusmodid.filter(|page| *page > 0)?;
        let file = self.nexusfileid.filter(|file| *file > 0);
        let file = file.map_or_else(String::new, |file| format!("?tab=files&file_id={file}"));
        Some(format!(
            "https://www.nexusmods.com/{domain}/mods/{page}{file}"
        ))
    }

    fn name(&self) -> String {
        // Its folder in Mod Manager's library is called as the mod.
        let folder = || {
            let path = self.moddescpath.as_deref()?.replace('\\', "/");
            let folder = path.rsplit_once('/')?.0;
            Some(file_name(folder).to_owned())
        };
        let name = self.modname.as_deref().map(str::trim);
        let name = name.filter(|name| !name.is_empty()).map(str::to_owned);
        name.or_else(folder)
            .unwrap_or_else(|| "a mod with no name".to_owned())
    }
}

/// Reads the list `bytes`, a file called `file`.
pub fn read(file: &str, bytes: &[u8]) -> Result<List, String> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let group: Group = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let game = match &*group.game {
        "LE1" => Game::Le1,
        "LE2" => Game::Le2,
        "LE3" => Game::Le3,
        other => {
            return Err(format!(
                "the list is for {other}, not the Legendary Edition (LE1, LE2 or LE3)"
            ));
        }
    };
    let mut left = Vec::new();
    let mut mods = Vec::with_capacity(group.mods.len() + group.asimods.len());
    for listed in group.mods {
        let listed: Listed = serde_json::from_value(listed).map_err(|error| error.to_string())?;
        let name = listed.name();
        let picked = listed
            .haschosenoptions
            .then(|| listed.allchosenoptions.clone());
        mods.push(Entry {
            from: listed.from(),
            at: None,
            own: Some(Own {
                game: group.game.clone(),
                name: name.clone(),
                moddesc: listed.moddeschash.unwrap_or_default().to_ascii_lowercase(),
                picked: picked.map(Option::unwrap_or_default),
            }),
            name,
        });
    }
    for asi in group.asimods {
        match plugin(asi.updategroup) {
            // umodm brings it with the mods that need it.
            Some(Plugin::Loader) => {}
            Some(Plugin::File { game: own, name }) if own == game => {
                let number = match own {
                    Game::Le1 => 1,
                    Game::Le2 => 2,
                    Game::Le3 => 3,
                };
                let (release, version) = (format!("{name}-v{}", asi.version), asi.version);
                let file = format!("LE{number}{name}-v{version}.0.asi");
                mods.push(Entry {
                    name: format!("{name} (LE{number})"),
                    from: Some(format!(
                        "https://github.com/ME3Tweaks/LExASIs/releases/download/{release}/{file}"
                    )),
                    at: Some(format!("{}/Binaries/Win64/ASI/{file}", own.folder())),
                    own: None,
                });
            }
            _ => left.push(format!(
                "the ASI plugin number {} for {}, which umodm does not know",
                asi.updategroup, group.game
            )),
        }
    }
    if !group.texturemodfiles.is_empty() {
        let names = group.texturemodfiles.iter().filter_map(|own| {
            let path = own["path"].as_str()?.replace('\\', "/");
            Some(file_name(&path).to_owned())
        });
        let names: Vec<String> = names.collect();
        left.push(format!(
            "textures for Mass Effect Modder (.mem), which umodm cannot install. If their pages \
             also have M3TO files, add those: {}",
            names.join(", ")
        ));
    }
    let name = match group.queuename.trim() {
        "" => file
            .rsplit_once('.')
            .map_or(file, |(stem, _)| stem)
            .to_owned(),
        name => name.to_owned(),
    };
    Ok(List { name, mods, left })
}

/// What the entries `mods` of a list answer to the choices of the mod whose files are
/// `paths`.
pub fn answers(mods: &[String], paths: &[String], read: &Bytes<'_>) -> Result<Answers, String> {
    let mut out = Answers::default();
    let starts = Starts {
        sizes: &|_| 0,
        read: &|_| None,
        wanted: RefCell::default(),
    };
    let Some(compiled) = compile(paths, read, &starts)? else {
        return Ok(out);
    };
    let roots = several::roots(paths);
    let inis: Vec<(&str, &[u8])> = roots
        .iter()
        .filter_map(|root| {
            let file = paths.iter().find(|path| {
                let rest = path.strip_prefix(root);
                rest.is_some_and(|rest| rest.eq_ignore_ascii_case("moddesc.ini"))
            });
            Some((*root, read(file?)?))
        })
        .collect();
    // Each mod of the archive the list has, with what is picked in it.
    let mut listed: BTreeMap<&str, Option<Vec<String>>> = BTreeMap::new();
    for entry in mods {
        let entry: Json = serde_json::from_str(entry).map_err(|error| error.to_string())?;
        let Ok(own) = Own::deserialize(&entry["own"]) else {
            continue;
        };
        let Some((root, ini)) = part(&own, &inis) else {
            continue;
        };
        let keys = option_keys(&ini);
        let gone = own.picked.iter().flatten();
        let gone = gone.filter(|key| !keys.iter().any(|known| known.eq_ignore_ascii_case(key)));
        out.unknown.extend(gone.cloned());
        listed.insert(root, own.picked);
    }
    if listed.is_empty() {
        return Ok(out);
    }
    for choice in &compiled.choices {
        if let Some(value) = answer(choice, &listed) {
            out.choices.insert(choice.id.clone(), value.to_owned());
        }
    }
    Ok(out)
}

/// The mod `own` is in the archive, by its folder: its author may have changed it since,
/// and its name then says which it is.
fn part<'a>(own: &Own, inis: &[(&'a str, &[u8])]) -> Option<(&'a str, Ini)> {
    let same = |bytes: &[u8]| format!("{:x}", md5::compute(bytes)) == own.moddesc;
    let found = inis.iter().find(|(_, bytes)| same(bytes)).copied();
    if let Some((root, bytes)) = found {
        return Some((root, Ini::parse(bytes)));
    }
    let of_game = inis.iter().map(|(root, bytes)| (*root, Ini::parse(bytes)));
    let mut of_game: Vec<(&str, Ini)> = of_game
        .filter(|(_, ini)| ini.get("ModInfo", "game") == Some(&own.game))
        .collect();
    let named = |(_, ini): &(&str, Ini)| ini.get("ModInfo", "modname") == Some(&own.name);
    let at = of_game.iter().position(named);
    match (at, of_game.len()) {
        (Some(at), _) => Some(of_game.swap_remove(at)),
        (None, 1) => of_game.pop(),
        _ => None,
    }
}

/// The value of `choice` a list with the mods `listed` picks; none when it says nothing of
/// it, or what umodm picks by itself.
fn answer<'c>(choice: &'c Choice, listed: &BTreeMap<&str, Option<Vec<String>>>) -> Option<&'c str> {
    let has = |by: &By| match by {
        By::Nothing | By::Player => false,
        By::Mod(root) => listed.contains_key(&**root),
        By::Option(key) => listed.get(&*choice.root).is_some_and(|picked| {
            let mut picked = picked.iter().flatten();
            picked.any(|own| own.eq_ignore_ascii_case(key))
        }),
    };
    let of_mods = matches!(
        choice.values.first().map(|value| &value.by),
        Some(By::Mod(_))
    );
    if !of_mods && listed.get(&*choice.root).is_none_or(Option::is_none) {
        return None;
    }
    let value = match choice.values.iter().find(|value| has(&value.by)) {
        Some(value) => &*value.id,
        None => choice
            .values
            .iter()
            .find(|value| value.by == By::Nothing)
            .map(|_| NO)?,
    };
    let follows = choice
        .values
        .iter()
        .any(|value| value.default_when.is_some());
    (follows || choice.default.as_deref() != Some(value)).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(mods: &str, more: &str) -> List {
        let text = format!(
            "\u{FEFF}{{\"game\": \"LE3\", \"queuename\": \"LE3 mods\", \"mods\": [{mods}]{more}}}"
        );
        read("LE3.biq2", text.as_bytes()).unwrap()
    }

    /// An entry of the mod `moddesc` with the options `picked`, as the list gives it back.
    fn entry(name: &str, moddesc: &str, picked: &[&str]) -> String {
        let hash = format!("{:x}", md5::compute(moddesc));
        let text = serde_json::json!({
            "modname": name, "moddeschash": hash, "haschosenoptions": true,
            "allchosenoptions": picked, "userchosenoptions": [{"IsPlus": true, "Key": "a"}],
        });
        let list = list(&text.to_string(), "");
        serde_json::to_string(&list.mods[0]).unwrap()
    }

    fn answered(files: &[(&str, &str)], mods: &[String]) -> Answers {
        let paths: Vec<String> = files.iter().map(|(path, _)| (*path).to_owned()).collect();
        let read = |path: &str| {
            let file = files.iter().find(|(own, _)| *own == path);
            file.map(|(_, text)| text.as_bytes())
        };
        answers(mods, &paths, &read).unwrap()
    }

    fn told(answers: &Answers) -> Vec<(&str, &str)> {
        let choices = answers.choices.iter();
        choices.map(|(id, value)| (&**id, &**value)).collect()
    }

    #[test]
    fn a_list_has_its_mods_plugins_and_what_is_left() {
        let mods = r#"
            {"modname": "Two words", "downloadlink": "https://nexusmods.com/m/mods/5?tab=files&file_id=7"},
            {"modname": "No file", "nexusmodid": 9},
            {"moddescpath": "LE3\\By hand\\moddesc.ini", "downloadlink": null}"#;
        let more = r#", "asimods": [{"updategroup": 31, "version": 2},
            {"updategroup": 46, "version": 2}, {"updategroup": 999, "version": 1}],
            "texturemodfiles": [{"hash": "1", "path": "LE3\\Hands.mem"}, {"path": "Eyes.mem"}]"#;
        let list = list(mods, more);
        assert_eq!(list.name, "LE3 mods");
        let mods: Vec<_> = list
            .mods
            .iter()
            .map(|own| (&*own.name, own.from.as_deref()))
            .collect();
        assert_eq!(
            mods,
            [
                (
                    "Two words",
                    Some("https://nexusmods.com/m/mods/5?tab=files&file_id=7")
                ),
                (
                    "No file",
                    Some("https://www.nexusmods.com/masseffectlegendaryedition/mods/9")
                ),
                ("By hand", None),
                (
                    "PNGScreenshots (LE3)",
                    Some(
                        "https://github.com/ME3Tweaks/LExASIs/releases/download/\
                         PNGScreenshots-v2/LE3PNGScreenshots-v2.0.asi"
                    )
                ),
            ]
        );
        let at = list.mods[3].at.as_deref();
        assert_eq!(
            at,
            Some("Game/ME3/Binaries/Win64/ASI/LE3PNGScreenshots-v2.0.asi")
        );
        assert!(list.left[0].contains("number 999"));
        assert!(list.left[1].ends_with("Hands.mem, Eyes.mem"));
        assert!(
            read("a.biq2", br#"{"game": "ME3"}"#)
                .unwrap_err()
                .contains("is for ME3")
        );
    }

    const OPTIONS: &str = "[ModInfo]\ngame=LE3\nmodname=Coat\n[CUSTOMDLC]\nsourcedirs=DLC_MOD_A\n\
        destdirs=DLC_MOD_A\naltfiles=(Condition=COND_MANUAL,FriendlyName=Red,OptionGroup=Colour,\
        ModOperation=OP_SUBSTITUTE,ModFile=DLC_MOD_A/a.pcc,AltFile=red.pcc,CheckedByDefault=true),\
        (Condition=COND_MANUAL,FriendlyName=Blue,OptionGroup=Colour,ModOperation=OP_SUBSTITUTE,\
        ModFile=DLC_MOD_A/a.pcc,AltFile=blue.pcc),(Condition=COND_MANUAL,FriendlyName=Hood,\
        OptionKey=hood,ModOperation=OP_INSTALL,ModFile=DLC_MOD_A/h.pcc,AltFile=hood.pcc),\
        (Condition=COND_MANUAL,FriendlyName=Gloves,OptionKey=gloves,CheckedByDefault=true,\
        ModOperation=OP_INSTALL,ModFile=DLC_MOD_A/g.pcc,AltFile=gloves.pcc)\n";

    #[test]
    fn what_was_picked_answers_the_choices_and_no_default_is_told() {
        let files = [
            ("moddesc.ini", OPTIONS),
            ("DLC_MOD_A/a.pcc", ""),
            ("red.pcc", ""),
            ("blue.pcc", ""),
            ("hood.pcc", ""),
            ("gloves.pcc", ""),
        ];
        // As `option_key` makes it, of the name and the group.
        let blue = &option_keys(&Ini::parse(OPTIONS.as_bytes()))[1];
        let own = answered(&files, &[entry("Coat", OPTIONS, &[blue, "HOOD", "gone"])]);
        assert_eq!(
            told(&own),
            [("colour", "blue"), ("gloves", "no"), ("hood", "yes")]
        );
        assert_eq!(own.unknown, ["gone"]);
        // An author's new version of the mod is known by its name.
        let older = entry("Coat", "another", &["hood", "gloves"]);
        assert_eq!(told(&answered(&files, &[older])), [("hood", "yes")]);
        // Nobody was asked.
        let asked_nobody = r#"{"name": "Coat", "own": {"game": "LE3", "name": "Coat",
            "moddesc": "", "picked": null}}"#;
        let own = answered(&files, &[asked_nobody.to_owned()]);
        assert!(own.choices.is_empty() && own.unknown.is_empty());
    }

    #[test]
    fn a_part_of_an_archive_the_list_does_not_have_stays_out() {
        let of = |game: &str| {
            format!(
                "[ModInfo]\ngame={game}\nmodname=Calm\n[BASEGAME]\nnewfiles=a.pcc\n\
                     replacefiles=BIOGame/a.pcc\n"
            )
        };
        let (two, three) = (of("LE2"), of("LE3"));
        let files = [
            ("LE2/moddesc.ini", &*two),
            ("LE2/a.pcc", ""),
            ("LE3/moddesc.ini", &*three),
            ("LE3/a.pcc", ""),
        ];
        let own = answered(&files, &[entry("Calm", &three, &[])]);
        assert_eq!(told(&own), [("mass-effect-2", "no")]);
        let both = [entry("Calm", &two, &[]), entry("Calm", &three, &[])];
        assert!(answered(&files, &both).choices.is_empty());
    }
}
