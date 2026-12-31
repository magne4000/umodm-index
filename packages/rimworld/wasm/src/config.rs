//! The `mods_config` writer: `Config/ModsConfig.xml`, the list of the mods the
//! game loads, in order.
//!
//! The game writes this file too, for the mods the user turns on in it, those
//! of the Steam Workshop included. They stay, in their order: umodm's come
//! after them, but for those that load before the game's own content, which
//! come just before it. A comment names the ones umodm put there, so the next
//! list drops what the profile no longer has; the game skips comments.
//!
//! umodm lists a Workshop mod too when another one needs it. One the user has on
//! in the game stays theirs, where it is; any other is turned on as umodm's own
//! are, and off again with them.
//!
//! A list of another version of the game is dropped whole when the game
//! starts, so the file takes the version the mods were read for. Expansions
//! the file does not know of are the game's to add.

use std::collections::BTreeMap;

use roxmltree::{Document, Node};
use serde_json::Value;

use crate::about::{CORE, decode, short_version};
use crate::compile::field;

/// What starts the comment naming the mods umodm turned on.
const MARK: &str = "umodm:";

/// The Workshop's copy of a mod that is also in Mods/.
const WORKSHOP: &str = "_steam";

/// The field umodm adds to a mod the user has through the Workshop.
const IN_WORKSHOP: &str = "Workshop";

const EMPTY: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModsConfigData>\n  \
                     <activeMods>\n  </activeMods>\n</ModsConfigData>\n";

/// The packageId of the mod the list names `id`.
fn own(id: &str) -> &str {
    id.strip_suffix(WORKSHOP).unwrap_or(id)
}

/// Renders the file: `metadata` is the JSON array of each entry's library
/// metadata (member path -> field -> value), in load order.
pub fn render(prior: Option<&[u8]>, metadata: &str) -> Result<Vec<u8>, String> {
    let entries: Vec<BTreeMap<String, BTreeMap<String, Value>>> =
        serde_json::from_str(metadata).map_err(|e| format!("invalid metadata: {e}"))?;
    let text = prior.map_or_else(|| EMPTY.to_owned(), decode);
    let document =
        Document::parse(&text).map_err(|e| format!("ModsConfig.xml is not valid XML: {e}"))?;
    let root = document.root_element();
    let child = |name: &str| root.children().find(|node| node.has_tag_name(name));
    let active = child("activeMods").ok_or("activeMods is missing from ModsConfig.xml")?;
    let mut mine: Vec<&str> = active
        .children()
        .filter(Node::is_comment)
        .filter_map(|comment| comment.text()?.trim().strip_prefix(MARK))
        .flat_map(|ids| ids.split(',').map(str::trim))
        .collect();
    let on: Vec<String> = active
        .children()
        .filter(|node| node.has_tag_name("li"))
        .map(|item| item.text().unwrap_or_default().trim().to_lowercase())
        .collect();

    let mut early: Vec<&str> = Vec::new();
    let mut late: Vec<&str> = Vec::new();
    let mut game = None;
    for fields in entries.iter().flat_map(BTreeMap::values) {
        let text = |key: &str| fields.get(key).and_then(Value::as_str);
        let Some(id) = text(field::PACKAGE_ID) else {
            continue;
        };
        game = text(field::GAME_VERSION).or(game);
        if fields.contains_key(IN_WORKSHOP)
            && !mine.contains(&id)
            && on.iter().any(|other| own(other) == id)
        {
            continue;
        }
        let list = if fields.contains_key(field::BEFORE_CORE) {
            &mut early
        } else {
            &mut late
        };
        list.push(id);
    }

    mine.extend(early.iter().chain(&late));
    let theirs =
        |id: &String| !id.is_empty() && !mine.contains(&own(id)) && !mine.contains(&id.as_str());
    let mut kept: Vec<String> = on.into_iter().filter(theirs).collect();
    let core = kept.iter().position(|id| id == CORE).unwrap_or_else(|| {
        kept.insert(0, CORE.to_owned());
        0
    });

    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut list = format!("<activeMods>{newline}");
    let named: Vec<&str> = early.iter().chain(&late).copied().collect();
    if !named.is_empty() {
        // `--` cannot be in a comment.
        let named: Vec<&str> = named.into_iter().filter(|id| !id.contains("--")).collect();
        list += &format!("    <!-- {MARK} {} -->{newline}", named.join(", "));
    }
    let kept: Vec<&str> = kept.iter().map(String::as_str).collect();
    for id in [&kept[..core], &early, &kept[core..], &late]
        .into_iter()
        .flatten()
    {
        list += &format!("    <li>{id}</li>{newline}");
    }
    list += "  </activeMods>";

    // From the end of the file, so an earlier edit's place stays right.
    let mut edits = vec![(active.range(), list)];
    if let Some(game) = game {
        match child("version") {
            Some(version)
                if short_version(version.text().unwrap_or_default()) != short_version(game) =>
            {
                edits.push((version.range(), format!("<version>{game}</version>")));
            }
            Some(_) => {}
            None => {
                let at = active.range().start;
                edits.push((at..at, format!("<version>{game}</version>{newline}  ")));
            }
        }
    }
    edits.sort_by_key(|(range, _)| std::cmp::Reverse((range.start, range.end)));
    let mut out = text.clone();
    for (range, text) in edits {
        out.replace_range(range, &text);
    }
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, more: &str) -> String {
        format!(r#"{{"About/About.xml": {{"PackageId": "{id}"{more}}}}}"#)
    }

    fn written(prior: Option<&str>, entries: &[String]) -> String {
        let bytes = render(
            prior.map(str::as_bytes),
            &format!("[{}]", entries.join(",")),
        );
        String::from_utf8(bytes.unwrap()).unwrap()
    }

    fn listed(text: &str) -> Vec<String> {
        text.lines()
            .filter_map(|line| line.trim().strip_prefix("<li>")?.strip_suffix("</li>"))
            .map(str::to_owned)
            .collect()
    }

    const GAMES: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<ModsConfigData>\r\n  \
        <version>1.5.4104 rev435</version>\r\n  <activeMods>\r\n    <li>brrainz.harmony</li>\r\n    \
        <li>ludeon.rimworld</li>\r\n    <li>ludeon.rimworld.royalty</li>\r\n    \
        <li>Workshop.Mod</li>\r\n  </activeMods>\r\n  <knownExpansions>\r\n    \
        <li>ludeon.rimworld.royalty</li>\r\n  </knownExpansions>\r\n</ModsConfigData>";

    #[test]
    fn a_game_never_started_gets_a_list_of_its_own() {
        let version = r#", "GameVersion": "1.5.4104 rev435""#;
        let text = written(
            None,
            &[
                entry("me.mod", version),
                entry("brrainz.harmony", r#", "BeforeCore": 1"#),
            ],
        );
        assert_eq!(
            text,
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModsConfigData>\n  \
             <version>1.5.4104 rev435</version>\n  <activeMods>\n    \
             <!-- umodm: brrainz.harmony, me.mod -->\n    <li>brrainz.harmony</li>\n    \
             <li>ludeon.rimworld</li>\n    <li>me.mod</li>\n  </activeMods>\n</ModsConfigData>\n"
        );
    }

    #[test]
    fn the_users_own_mods_stay_and_umodms_go_with_the_profile() {
        let first = written(
            Some(GAMES),
            &[
                entry("me.mod", ""),
                entry("me.other", ""),
                entry("zetrith.prepatcher", r#", "BeforeCore": 1"#),
            ],
        );
        assert_eq!(
            listed(&first),
            [
                "brrainz.harmony",
                "zetrith.prepatcher",
                "ludeon.rimworld",
                "ludeon.rimworld.royalty",
                "workshop.mod",
                "me.mod",
                "me.other",
                "ludeon.rimworld.royalty",
            ]
        );
        assert!(first.contains("</activeMods>\r\n  <knownExpansions>\r\n"));
        assert_eq!(first.matches('\n').count(), first.matches("\r\n").count());
        let second = written(Some(&first), &[entry("me.other", "")]);
        assert_eq!(
            listed(&second)[..5],
            [
                "brrainz.harmony",
                "ludeon.rimworld",
                "ludeon.rimworld.royalty",
                "workshop.mod",
                "me.other"
            ]
        );
        assert_eq!(second, written(Some(&second), &[entry("me.other", "")]));
    }

    #[test]
    fn a_mod_the_workshop_also_has_is_listed_once() {
        let prior = GAMES.replace("Workshop.Mod", "me.mod_steam");
        let text = written(Some(&prior), &[entry("me.mod", "")]);
        assert!(!text.contains("me.mod_steam"), "{text}");
    }

    #[test]
    fn a_workshop_mod_another_needs_is_turned_on_unless_the_user_did() {
        let harmony = entry("brrainz.harmony", r#", "BeforeCore": 1, "Workshop": 1"#);
        let library = entry("unlimitedhugs.hugslib", r#", "Workshop": 1"#);
        let mods = [harmony, library, entry("me.mod", "")];
        let first = written(Some(GAMES), &mods);
        assert!(first.contains("<!-- umodm: unlimitedhugs.hugslib, me.mod -->"));
        assert_eq!(
            listed(&first)[..6],
            [
                "brrainz.harmony",
                "ludeon.rimworld",
                "ludeon.rimworld.royalty",
                "workshop.mod",
                "unlimitedhugs.hugslib",
                "me.mod"
            ]
        );
        assert_eq!(first, written(Some(&first), &mods));
        // Nothing needs them any more: the one the user turned on stays.
        let last = written(Some(&first), &[]);
        assert_eq!(
            listed(&last),
            listed(GAMES)
                .iter()
                .map(|id| id.to_lowercase())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_list_follows_the_games_version() {
        let new = r#", "GameVersion": "1.6.4566 rev600""#;
        let text = written(Some(GAMES), &[entry("me.mod", new)]);
        assert!(text.contains("<version>1.6.4566 rev600</version>\r\n  <activeMods>"));
        // The game's own words stay while the version is the same.
        let same = r#", "GameVersion": "1.5.4200 rev1""#;
        let text = written(Some(GAMES), &[entry("me.mod", same)]);
        assert!(text.contains("<version>1.5.4104 rev435</version>"));
    }

    #[test]
    fn a_file_it_cannot_read_is_left_alone() {
        assert!(render(Some(b"<ModsConfigData>"), "[]").is_err());
        assert!(render(Some(b"<ModsConfigData/>"), "[]").is_err());
        assert!(render(None, "{}").is_err());
    }
}
