//! FFNx's log, by `hext.cpp` of julianxhokaxhiu/FFNx. It names the Hext patches it
//! applies, and no texture or other file it reads.

use crate::loaded::{File, Logged, Named, Outcome, Told};

/// What FFNx says of each mod that has a Hext patch. It calls one by its file.
pub fn told(log: &str, files: &[File]) -> Told {
    Told {
        mods: log.lines().filter_map(applied).collect(),
        // One that waits for a place in the game is named once the player is there, so
        // one it does not name may still come.
        complete: false,
        failed_alone: false,
        names: { files.iter() }
            .map(|file| vec![named(&file.path)])
            .collect(),
    }
}

fn named(path: &str) -> Named {
    let file = path.rsplit(['/', '\\', ':']).next().unwrap_or(path);
    Named {
        name: file.to_owned(),
        version: None,
    }
}

/// `[00000000] TRACE: Applied Hext patch: hext/ff7/en\\umodm-0001.txt`, or `Applied
/// delayed Hext patch: ` for one that waited.
fn applied(line: &str) -> Option<Logged> {
    let (_, said) = line.split_once("TRACE: Applied ")?;
    let said = said.strip_prefix("delayed ").unwrap_or(said);
    let path = said.strip_prefix("Hext patch: ")?;
    Some(Logged {
        mod_: named(path.trim_end()),
        outcome: Outcome::Loaded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffnx_names_each_hext_patch_it_applies() {
        // What 1.26.2.0 wrote.
        let log = "\
[00000000] INFO: FFNx driver version 1.26.2.0
[00000000] TRACE: Applied Hext patch: hext/ff7/en\\FFNx._GLOBALS.txt
[00000000] TRACE: Applied Hext patch: hext/ff7/en\\umodm-0001.txt\r
[00000641] TRACE: MODE_MAIN_MENU
[00000641] TRACE: Applied delayed Hext patch: hext/ff7/en\\umodm-0002.txt
";
        let file = File {
            path: "game:hext/ff7/en/umodm-0002.txt".to_owned(),
            bytes: None,
        };
        let told = told(log, &[file]);
        let mods = told.mods.iter().map(|it| &*it.mod_.name);
        let all = ["FFNx._GLOBALS.txt", "umodm-0001.txt", "umodm-0002.txt"];
        assert_eq!(mods.collect::<Vec<_>>(), all);
        assert_eq!(told.names[0][0].name, "umodm-0002.txt");
        assert!(!told.complete);
    }
}
