//! What mounts a DLC folder: `Mount.dlc` in LE2 and LE3, `AutoLoad.ini` in
//! LE1, whose DLC system ME3Tweaks' Autoload Enabler plugin brings back.
//! https://github.com/ME3Tweaks/LegendaryExplorer/blob/Beta/LegendaryExplorer/LegendaryExplorerCore/GameFilesystem/MountFile.cs
//! https://www.me3tweaks.com/blog/modding/dlc-modding-for-mass-effect-1-legendary-edition

use crate::ini::Ini;
use crate::merge::package;

/// One of the edition's three games.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Game {
    Le1,
    Le2,
    Le3,
}

impl Game {
    /// Its folder in the game's.
    pub fn folder(self) -> &'static str {
        match self {
            Self::Le1 => "Game/ME1",
            Self::Le2 => "Game/ME2",
            Self::Le3 => "Game/ME3",
        }
    }

    /// The game its packages are of.
    pub fn of_package(self) -> package::Game {
        match self {
            Self::Le1 => package::Game::Le1,
            Self::Le2 => package::Game::Le2,
            Self::Le3 => package::Game::Le3,
        }
    }

    /// The file that mounts a DLC folder, by its path there.
    pub fn mount(self) -> &'static str {
        match self {
            Self::Le1 => "AutoLoad.ini",
            Self::Le2 | Self::Le3 => "CookedPCConsole/Mount.dlc",
        }
    }
}

/// Whether the file at `path` in a DLC folder is the one that mounts it.
pub fn is_mount(path: &str) -> bool {
    let is = |game: Game| path.eq_ignore_ascii_case(game.mount());
    is(Game::Le1) || is(Game::Le2)
}

/// The DLC folder that the file at `path` mounts, if it is a mount file; the
/// original trilogy's included.
pub fn mounted(path: &str) -> Option<&str> {
    let (folder, file) = path.rsplit_once('/')?;
    if file.eq_ignore_ascii_case("AutoLoad.ini") {
        return Some(folder);
    }
    let (above, cooked) = folder.rsplit_once('/')?;
    let cooked = ["CookedPCConsole", "CookedPC"]
        .iter()
        .any(|c| cooked.eq_ignore_ascii_case(c));
    (cooked && file.eq_ignore_ascii_case("Mount.dlc")).then_some(above)
}

/// The mount priority `bytes`, a DLC folder's mount file for `game`, gives.
pub fn priority(game: Game, bytes: &[u8]) -> Result<i64, String> {
    let short = |at: usize| {
        let bytes = bytes.get(at..at + 2).ok_or("unexpected end of file")?;
        Ok(i64::from(u16::from_le_bytes([bytes[0], bytes[1]])))
    };
    match game {
        Game::Le1 => Ini::parse(bytes)
            .get("ME1DLCMOUNT", "ModMount")
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| "ModMount is missing or invalid in [ME1DLCMOUNT]".into()),
        Game::Le2 => short(0x0C),
        Game::Le3 => short(0x10),
    }
}

/// The game `bytes`, a `Mount.dlc`, is for: a mod of the original trilogy has
/// other packages, which the Legendary Edition cannot load.
pub fn game_of(bytes: &[u8]) -> Result<Game, &'static str> {
    match bytes.first() {
        None => Err("an unknown game"),
        Some(0) => Err("the original Mass Effect 2"),
        Some(0xAC) => Ok(Game::Le2),
        Some(_) if bytes.get(4..8) == Some(&[0xAC, 0x02, 0, 0]) => {
            Err("the original Mass Effect 3")
        }
        Some(_) => Ok(Game::Le3),
    }
}
