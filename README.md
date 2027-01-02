# umodm-index

The package index of [umodm](https://github.com/magne4000/umodm): one plugin
package per game. CI checks every pull request; on merge it builds the next
snapshot of the index, signs its list of games, and publishes it as this repo's latest
release, where umodm downloads it (`PLUGINS.md` §8 to §10 in the umodm repo).

```text
packages/<id>/            one package (PLUGINS.md §3)
  umodm.toml              its manifest: id, version, api, games, provides
  games/<id>.toml         the game definition (SPEC.md §12)
  fixtures/<name>/        conformance fixtures: fixture.toml, cases/<case>/case.toml
  wasm/                   optional: the Rust crate built into package.wasm
wit/plugin.wit            the plugin API's WIT, a copy of umodm's
Cargo.toml                the workspace of every wasm/ crate; Cargo.lock pins it
rust-toolchain.toml       the one toolchain package code builds with
tests/                    made-up folders of games, by which umodm must know them,
                          and made-up loaders, of which an undo must leave nothing
minisign.pub              the public key lists are signed with
umodm.rev                 the umodm commit CI builds and checks with
```

| Package | Game | Code |
|---|---|---|
| `minecraft` | Minecraft Java Edition, on Fabric, Quilt, NeoForge or Forge, from the Minecraft Launcher | `jar`, a format that reads what a mod jar and the jars inside it declare to their loader |
| `stardew` | Stardew Valley | `manifest`, a format that reads each mod folder's `manifest.json`: its UniqueID and version, and the mods it needs; `smapi`, which reads SMAPI's log |
| `mele` | Mass Effect Legendary Edition | `moddesc`, a format that reads ME3Tweaks Mod Manager mods (`moddesc.ini`) and DLC folders, with their mount priorities; `merge`, a transform that applies their merge files (`.m3m`) and the lists Mod Manager reads in DLC folders to the games' packages and settings; `mem`, a container that turns the texture files of Mass Effect Modder (`.mem`) into what LE Texture Override loads. This package is under the GPL-3, as Mod Manager's own code is |
| `skyrimse` | Skyrim Special Edition | none |
| `skyrim` | Skyrim, the 2011 one | none |
| `skyrimvr` | Skyrim VR | none |
| `enderal` | Enderal | none |
| `enderalse` | Enderal Special Edition | none |
| `fallout4` | Fallout 4 | none |
| `fallout4vr` | Fallout 4 VR | none |
| `starfield` | Starfield | none |
| `oblivion` | The Elder Scrolls IV: Oblivion | none |
| `fallout3` | Fallout 3 | none |
| `falloutnv` | Fallout: New Vegas | none |
| `morrowind` | The Elder Scrolls III: Morrowind, and OpenMW, another program that plays it | `mwse` and `openmw`, which read the logs of MWSE and OpenMW |
| `bannerlord` | Mount & Blade II: Bannerlord | `module`, a format that reads the `SubModule.xml` of a mod's modules: the folder of each, and what they need |
| `ksp` | Kerbal Space Program | none |
| `terraria` | Terraria, on tModLoader | `tmod`, a format that reads which Terraria a mod's `.tmod` is made for; `tmodloader`, which reads tModLoader's log |
| `wow` | World of Warcraft | none |
| `sims4` | The Sims 4 | none |
| `gta5` | Grand Theft Auto V Enhanced | none |
| `rdr2` | Red Dead Redemption 2 | none |
| `helldivers2` | Helldivers 2 | `manifest`, a format that reads the options of a mod's `manifest.json` |
| `mhw` | Monster Hunter: World | none |
| `mhrise` | Monster Hunter Rise | none |
| `mhwilds` | Monster Hunter Wilds | none |
| `re2` | Resident Evil 2 (2019), with or without ray tracing | none |
| `re3` | Resident Evil 3 (2020), with or without ray tracing | none |
| `re4` | Resident Evil 4 (2023) | none |
| `re9` | Resident Evil Requiem | none |
| `dd2` | Dragon's Dogma 2 | none |
| `sf6` | Street Fighter 6 | none |
| `dmc5` | Devil May Cry 5 | none |
| `cp2077` | Cyberpunk 2077 | none |
| `witcher3` | The Witcher 3: Wild Hunt, as the Remastered, the Next-Gen update or the classic game | `mod`, a format that tells what a mod changes of the game's own scripts, of the XML in its `xml.bundle` and of its menus, and the lines it adds to the player's settings; `merge`, a transform that makes one file of what several mods change of one |
| `elden_ring` | Elden Ring | `mod`, a format that reads the profile a mod ships for Mod Engine 3 or 2, and the param rows its `regulation.bin` changes; `param_merge`, a transform that merges them into the `regulation.bin` Mod Engine 3 serves |
| `valheim` | Valheim | none |
| `lethal_company` | Lethal Company | none |
| `repo` | R.E.P.O. | none |
| `risk_of_rain_2` | Risk of Rain 2 | none |
| `rounds` | ROUNDS | none |
| `peak` | PEAK | none |
| `content_warning` | Content Warning | none |
| `ultrakill` | ULTRAKILL | none |
| `inscryption` | Inscryption | none |
| `silksong` | Hollow Knight: Silksong | none |
| `schedule1` | Schedule I | none |
| `palworld` | Palworld | none |
| `hogwarts` | Hogwarts Legacy | none |
| `ready_or_not` | Ready or Not | none |
| `satisfactory` | Satisfactory | `mod`, a format that reads the `.uplugin` of a mod: its reference and version, the versions of the game, of the Satisfactory Mod Loader and of the mods it needs, and the files for each build of the game; `sml`, which reads the Satisfactory Mod Loader's log |
| `marvel_rivals` | Marvel Rivals | none |
| `oblivion_remastered` | The Elder Scrolls IV: Oblivion Remastered | none |
| `stellar_blade` | Stellar Blade | none |
| `stalker2` | S.T.A.L.K.E.R. 2: Heart of Chornobyl | none |
| `7dtd` | 7 Days to Die | none |
| `doom` | DOOM (1993), as DOOM + DOOM II | `wad`, a format that reads which game a WAD's maps are for |
| `rimworld` | RimWorld | `about`, a format that reads a mod's `About.xml`; `mods_config`, a writer of the game's `ModsConfig.xml`, the user's Workshop mods kept; one of those meets a need |
| `project_zomboid` | Project Zomboid | `mod_info`, a format that reads the `mod.info` of each mod in an archive or a Workshop item, for the game's own version: its id, what it requires, its maps, and which versions of the game it is for; `console`, which reads the game's log |
| `ff7` | Final Fantasy VII, the 2013 edition and the 2026 one | `iro`, a container that unpacks 7th Heaven archives; `seventh_heaven`, a format that reads their `mod.xml`; `ffnx`, which reads FFNx's log |
| `starbound` | Starbound, and OpenStarbound, another program that plays it | `mod`, a format that reads the `_metadata` of a mod's packs and folders: its name, priority and version, what it needs and what it loads after; `log`, which reads the game's log |
| `titanfall2` | Titanfall 2, and Northstar, another program that plays it and takes mods | `mod`, a format that finds the folders of a mod that Northstar loads, its plugins, and the names its `mod.json` files give; `northstar`, which reads Northstar's log |
| `bg3` | Baldur's Gate 3 | `pak`, a format that reads mod paks' `meta.lsx`, and whether they hold scripts, loose data and Native Mod Loader plugins; `modsettings`, a writer of the game's `modsettings.lsx` load order |

## Adding a game

Most games need data only.

1. Find a game that works like yours: a package here, or a game of the same
   corpus family in umodm's `corpus/corpus.toml`, or one of umodm's
   `fixtures/`.
2. Create `packages/<game id>/umodm.toml`:

   ```toml
   id = "<game id>"
   version = "0.1.0"
   api = "2.0"
   games = ["<game id>"]
   ```

3. Write `packages/<game id>/games/<game id>.toml`, as umodm's PLUGINS §2 shows step
   by step: the game, its planes, its hooks (SPEC §2 to §12). Name the game's program, `exe`, by
   which umodm knows the game's folder, with those of its builds for other
   systems, of the stores whose copy has another, and, as `exe_server`, of its
   dedicated server. Where such a program only starts the game, name what the
   game then runs as, `runs`: umodm changes nothing while that runs. Take each
   from a source you name, and no `exe` that another game has too. Pick
   install contracts, order
   semantics and writers from umodm's built-ins, by name (PLUGINS §6). Give
   the game's id in each store that sells it: umodm finds the installed copies
   by `[stores]`, and their folders by the macros of `[roots]` (SPEC §2).
   `picture` is the address of the game's cover on Steam, 600 by 900 pixels,
   as Steam's own list of its pictures gives it: see below.
4. Add a fixture, `fixtures/<name>/fixture.toml`, with `game = "<game id>"`,
   a fake `[tree]`, which `[[hook]]`s are present, the files of a hook's
   artifact when its `files` hold a glob (`artifact`), and a few fake
   `[[mod]]`s;
   then at least one case, `fixtures/<name>/cases/<case>/case.toml`, with the
   plan you expect (SPEC §13), and `[[expect.file]]` for what applying it
   leaves. Fixture files are small and made up: never game files or mod
   files. List the game's folders in `tests/folders.toml`, and in
   `tests/loaders.toml` what its loader leaves there once it ran, from the
   loader's sources.
5. Check it:

   ```sh
   umodm package check packages/<game id>
   python3 tests/folders.py
   python3 tests/loaders.py
   ```

6. Open a pull request that changes this one package. CI must pass, then a
   maintainer reviews it.

**Pictures.** umodm shows a game by the cover its store page has, which it
downloads from the store and keeps on the player's computer. This asks Steam for
it, `489830` being the game's id there:

```sh
curl -sG https://api.steampowered.com/IStoreBrowseService/GetItems/v1/ --data-urlencode \
  'input_json={"ids":[{"appid":489830}],"context":{"country_code":"US"},"data_request":{"include_assets":true}}' |
  jq -r '.response.store_items[] | "https://shared.steamstatic.com/store_item_assets/steam/apps/\(.appid)/\(.assets.library_capsule_2x)"'
```

A game Steam does not have goes without: umodm draws its first letter. Take no
picture whose owner forbids it, as Microsoft does without a licence.

**Changing a package.** A published version never changes: a change to what
it ships (`umodm.toml`, its game file, its code) needs a higher version. CI
compares a published version's manifest and game file with the last list, and
its code with its tag, `<id>@<version>`. Fixtures may change without one. Bump MAJOR when a change can
break a user's profiles or journal, MINOR for additions, PATCH for fixes
(PLUGINS §5).

**Code.** When no built-in fits, open an issue first: a built-in two games
can share is better than code one package owns. A package's own code is Rust,
in `packages/<id>/wasm/`, a member of this workspace, built for
`wasm32-unknown-unknown` with the toolchain `rust-toolchain.toml` pins, from
the WIT in `wit/` (PLUGINS §7). `umodm package check` builds it and writes
`package.wasm` at the package's root. Another machine than CI's may build
other bytes from the same source; CI's build is the one that ships. The
manifest lists what the code exports in `[[provides]]`, and each export needs
a fixture case that calls it.

## CI

`.github/workflows/index.yml` builds the umodm commit `umodm.rev` names, with
this index's URL and key embedded, as a release does. On a pull request it
runs:

```sh
umodm package check packages/<id>       # the package the pull request changes
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace         # the packages' code
umodm index check . --last <last>       # unique ids; each version unchanged, or new and higher
git diff <id>@<version> -- packages/<id> # a published version's code is its tag's
python3 umodm/tools/check.py --index .  # the corpus against the packages
python3 tests/folders.py                # each folder, for its own game and no other
python3 tests/loaders.py                # an undo leaves nothing of a loader
```

`<last>` holds the latest release's `games.list` and `packages-<serial>.bin`, which
umodm verifies as the app does. On main, CI then runs `umodm index build`, which checks
each new version, and puts it in the last snapshot in the place of the one before it.
CI signs the list with minisign, checks the result as the app does, tags each new
version `<id>@<version>`, and publishes the release `snapshot-<serial>`:

```text
games.list                the signed list: every version, with the hash of its files
packages-<serial>.bin     those files, of which umodm downloads what it lacks
```

A fresh umodm then refreshes from it and must list every package's game.

umodm is private for now: CI checks it out with a read-only deploy key, the
`UMODM_DEPLOY_KEY` secret, so pull requests from forks cannot run CI yet.

## Signing

Lists are signed with one minisign key, key id `AB42E4DE58FD6410`.
`minisign.pub` holds its public half, which umodm embeds through
`UMODM_INDEX_KEY`. Its secret half lives only in the `MINISIGN_SECRET_KEY`
Actions secret. To rotate it, a umodm release embeds the new key next to the
old one, and CI switches once every supported app has it (PLUGINS §10).

## Licence

Everything in this repo is under the MIT licence or the Apache License 2.0,
at your option: `LICENSE-MIT`, `LICENSE-APACHE`. But for `packages/mele`, whose
merges follow ME3Tweaks Mod Manager's code: it is under the GPL-3, like that
code (`packages/mele/LICENSE`).
