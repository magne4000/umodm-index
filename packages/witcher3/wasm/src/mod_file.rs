//! What each file of a mod's is, by where it lies.

use crate::merge::Kind;

/// The names of the game's own files of menus, which the game has more options in once
/// a mod's copy is merged; a mod's own menu has another name.
/// `bin/config/r4game/user_config_matrix/pc` of the game's three editions.
pub const MENUS: [&str; 13] = [
    "audio.xml",
    "display.xml",
    "gameplay.xml",
    "gamma.xml",
    "graphics.xml",
    "graphicsdx11.xml",
    "hdr.xml",
    "hidden.xml",
    "hud.xml",
    "input.xml",
    "localization.xml",
    "postprocess.xml",
    "rendering.xml",
];

/// A file of a mod's that umodm may merge with others'.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum File<'p> {
    /// A script, by its path among the game's: `game/player/r4Player.ws`. One that is
    /// `over` the game's own is meant to be put in its place.
    Script { rel: &'p str, over: bool },
    /// An archive of a mod folder.
    Bundle,
    /// One of the game's own files of menus, by its name.
    Menu(&'p str),
    /// Lines to add to the player's settings, by its name.
    Settings(&'p str),
}

/// What the file at `path` of a mod's is, if it is one that is merged.
pub fn file(path: &str) -> Option<File<'_>> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let is = |wanted: &str| ending.eq_ignore_ascii_case(wanted);
    let folders = || path.split('/').rev().skip(1);
    if is("ws") {
        let over = below(path, "content0").is_some();
        return below(path, "scripts").map(|rel| File::Script { rel, over });
    }
    if is("bundle") {
        // The game has every file of an expansion's, whoever else has one.
        let is_dlc = |folder: &str| {
            folder
                .get(..3)
                .is_some_and(|it| it.eq_ignore_ascii_case("dlc"))
        };
        return (!folders().any(is_dlc)).then_some(File::Bundle);
    }
    if is("xml") {
        return MENUS
            .iter()
            .any(|menu| menu.eq_ignore_ascii_case(name))
            .then_some(File::Menu(name));
    }
    (is("txt") || is("settings")).then_some(File::Settings(name))
}

/// What the text at `path` in an archive of a mod's is of.
pub fn kind(path: &str) -> Kind {
    let is_table = |ending: &str| ending.eq_ignore_ascii_case("csv");
    match path
        .rsplit_once('.')
        .is_some_and(|(_, ending)| is_table(ending))
    {
        true => Kind::Plain,
        false => Kind::Markup,
    }
}

/// The path of `path` below its first folder `folder`.
fn below<'p>(path: &'p str, folder: &str) -> Option<&'p str> {
    let mut rest = path;
    while let Some((first, next)) = rest.split_once('/') {
        if first.eq_ignore_ascii_case(folder) {
            return Some(next);
        }
        rest = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{File, file};

    #[test]
    fn a_file_is_known_by_its_place() {
        let hat = "Hats 1.2/mods/modHats/content/scripts/game/player/r4Player.ws";
        assert_eq!(
            file(hat),
            Some(File::Script {
                rel: "game/player/r4Player.ws",
                over: false
            })
        );
        assert_eq!(
            file("content/content0/Scripts/core/a.WS"),
            Some(File::Script {
                rel: "core/a.WS",
                over: true
            })
        );
        assert_eq!(file("loose.ws"), None);
        assert_eq!(file("modHats/content/blob0.bundle"), Some(File::Bundle));
        assert_eq!(file("DLC/dlcHats/content/blob0.bundle"), None);
        let menus = "bin/config/r4game/user_config_matrix/pc";
        assert_eq!(
            file(&format!("{menus}/Input.xml")),
            Some(File::Menu("Input.xml"))
        );
        assert_eq!(file(&format!("{menus}/hats.xml")), None);
        assert_eq!(
            file("keys/input.settings"),
            Some(File::Settings("input.settings"))
        );
    }
}
