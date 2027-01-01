//! The game's version, from its class `zombie/core/Core.class`. The class makes it
//! as it loads, from numbers in its code:
//!
//! ```java
//! private static final GameVersion gameVersion = new GameVersion(42, 23, 0, "");
//! ```
//!
//! Build 41 has two numbers there and a text. The class file's format:
//! https://docs.oracle.com/javase/specs/jvms/se21/html/jvms-4.html

use crate::version::Version;

/// The class whose first instance is the game's version; the next is the oldest
/// version whose mods still load.
const GAME_VERSION: &[u8] = b"zombie/core/GameVersion";

const NEW: u8 = 0xbb;
const DUP: u8 = 0x59;

/// The version in the bytes of `Core.class`. `None` for anything else.
pub fn game_version(class: &[u8]) -> Option<Version> {
    let (index, code) = index_of_class(class, GAME_VERSION)?;
    let [high, low] = index.to_be_bytes();
    let made = [NEW, high, low, DUP];
    (0..code.len())
        .filter(|&at| code[at..].starts_with(&made))
        .find_map(|at| {
            let mut rest = &code[at + made.len()..];
            let mut numbers = Vec::new();
            while let Some((number, after)) = pushed(rest) {
                numbers.push(number);
                rest = after;
            }
            match numbers[..] {
                [major, minor] => Some(Version::new(major, minor, 0)),
                [major, minor, patch] => Some(Version::new(major, minor, patch)),
                _ => None,
            }
        })
}

/// The number the first instruction of `code` pushes, and the code after it.
fn pushed(code: &[u8]) -> Option<(u32, &[u8])> {
    match code {
        // iconst_0 to iconst_5
        [op @ 0x03..=0x08, rest @ ..] => Some((u32::from(op - 0x03), rest)),
        // bipush, of a byte with a sign
        [0x10, number @ 0..=0x7f, rest @ ..] => Some((u32::from(*number), rest)),
        // sipush
        [0x11, high @ 0..=0x7f, low, rest @ ..] => {
            Some((u32::from(u16::from_be_bytes([*high, *low])), rest))
        }
        _ => None,
    }
}

/// The place of the class `name` in the constants of the class file `class`, and
/// the bytes after its constants.
fn index_of_class<'c>(class: &'c [u8], name: &[u8]) -> Option<(u16, &'c [u8])> {
    // The magic number, and the version of the format.
    let mut rest = class.strip_prefix(&[0xca, 0xfe, 0xba, 0xbe])?.get(4..)?;
    let mut take = |length: usize| {
        let (taken, after) = rest.split_at_checked(length)?;
        rest = after;
        Some(taken)
    };
    let number = |bytes: &[u8]| u16::from_be_bytes([bytes[0], bytes[1]]);
    let count = number(take(2)?);
    let mut text = None;
    let mut classes: Vec<(u16, u16)> = Vec::new();
    let mut at = 1;
    while at < count {
        match take(1)?[0] {
            1 => {
                let length = number(take(2)?);
                if take(length.into())? == name {
                    text = Some(at);
                }
            }
            7 => classes.push((at, number(take(2)?))),
            8 | 16 | 19 | 20 => drop(take(2)?),
            15 => drop(take(3)?),
            3 | 4 | 9..=12 | 17 | 18 => drop(take(4)?),
            // A long or a double takes two places.
            5 | 6 => {
                take(8)?;
                at += 1;
            }
            _ => return None,
        }
        at += 1;
    }
    let text = text?;
    let (own, _) = classes.into_iter().find(|(_, name)| *name == text)?;
    Some((own, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A class file whose initializer makes a `GameVersion` after another object,
    /// from the instructions `numbers`.
    fn class(numbers: &[u8]) -> Vec<u8> {
        let mut class = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 69, 0, 8];
        let mut text = |tag: &[u8], text: &str| {
            class.extend(tag);
            class.extend((text.len() as u16).to_be_bytes());
            class.extend(text.as_bytes());
        };
        text(&[1], "zombie/core/Other"); // 1
        text(
            &[7, 0, 1, 5, 0, 0, 0, 0, 0, 0, 0, 9, 1],
            "zombie/core/GameVersion",
        ); // 2, 3 and 4, 5
        class.extend([7, 0, 5, 8, 0, 1]); // 6, 7
        class.extend([0xbb, 0, 2, 0x59, 0x10, 7, 0x10, 7]);
        class.extend([0xbb, 0, 6, 0x59]);
        class.extend(numbers);
        class.extend([0x12, 7, 0xb7, 0, 9, 0xb3, 0, 9]);
        // The oldest version whose mods load.
        class.extend([0xbb, 0, 6, 0x59, 0x10, 42, 0x03, 0x03, 0x12, 7]);
        class
    }

    #[test]
    fn the_games_version_reads_from_its_class() {
        let build_42 = class(&[0x10, 42, 0x10, 23, 0x04]);
        assert_eq!(game_version(&build_42), Some(Version::new(42, 23, 1)));
        let build_41 = class(&[0x10, 41, 0x10, 78]);
        assert_eq!(game_version(&build_41), Some(Version::new(41, 78, 0)));
        let far = class(&[0x10, 42, 0x11, 1, 44, 0x03]);
        assert_eq!(game_version(&far), Some(Version::new(42, 300, 0)));
        // One cut short, or no class at all, tells nothing.
        assert_eq!(game_version(&build_42[..40]), None);
        assert_eq!(game_version(b"PK\x03\x04"), None);
    }
}
