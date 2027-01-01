//! The plugins Mod Manager installs beside mods, by the number of each in its manifest:
//! https://me3tweaks.com/mods/asi/getmanifest?AllGames=1

use crate::mount::Game;

/// What umodm does for a plugin a mod or a list asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Plugin {
    /// umodm installs it with the mods, as it is one of the game's loaders.
    Loader,
    /// It is a file of ME3Tweaks' plugins on GitHub.
    File {
        game: Game,
        /// What its releases call it.
        name: &'static str,
    },
}

/// The plugin whose number is `group`; none for one this does not know.
pub fn plugin(group: u32) -> Option<Plugin> {
    let of = |game, name| Some(Plugin::File { game, name });
    match group {
        // AutoTOC, Autoload Enabler and Texture Override.
        29..=32 | 87..=89 => Some(Plugin::Loader),
        35 => of(Game::Le1, "StreamingLevelsHUD"),
        38 => of(Game::Le2, "StreamingLevelsHUD"),
        36 => of(Game::Le1, "KismetLogger"),
        41 => of(Game::Le2, "KismetLogger"),
        40 => of(Game::Le3, "KismetLogger"),
        37 => of(Game::Le1, "SeqActLogEnabler"),
        73 => of(Game::Le2, "SeqActLogEnabler"),
        74 => of(Game::Le3, "SeqActLogEnabler"),
        43 => of(Game::Le1, "Bio2DAPrinter"),
        44 => of(Game::Le1, "PNGScreenshots"),
        45 => of(Game::Le2, "PNGScreenshots"),
        46 => of(Game::Le3, "PNGScreenshots"),
        47 => of(Game::Le1, "LinkerPrinter"),
        48 => of(Game::Le2, "LinkerPrinter"),
        49 => of(Game::Le3, "LinkerPrinter"),
        51 => of(Game::Le1, "SSRUnlocker"),
        70 => of(Game::Le1, "DebugLogger"),
        71 => of(Game::Le2, "DebugLogger"),
        72 => of(Game::Le3, "DebugLogger"),
        75 => of(Game::Le1, "ConsoleExtension"),
        76 => of(Game::Le2, "ConsoleExtension"),
        77 => of(Game::Le3, "ConsoleExtension"),
        78 => of(Game::Le2, "HotReload"),
        83 => of(Game::Le1, "FunctionLogger"),
        84 => of(Game::Le2, "FunctionLogger"),
        85 => of(Game::Le3, "FunctionLogger"),
        _ => None,
    }
}
