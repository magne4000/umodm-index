//! What a `.tmod` file says of itself at its start: `TMOD`, then the version of
//! the tModLoader that built it, as .NET writes a text.
//!
//! <https://github.com/tModLoader/tModLoader/wiki/.tmod-File-format>

/// How much of a file holds all that is read of it.
pub const HEAD: u64 = 64;

/// The Terraria that the tModLoader which built the mod starting with `head`
/// was made for; `None` for a file that is no `.tmod`.
pub fn game(head: &[u8]) -> Option<&'static str> {
    let (&length, rest) = head.strip_prefix(b"TMOD")?.split_first()?;
    let version = std::str::from_utf8(rest.get(..usize::from(length))?).ok()?;
    let mut numbers = version.split('.').map(str::parse::<u32>);
    let mut next = || numbers.next().unwrap_or(Ok(0)).ok();
    Some(terraria([next()?, next()?, next()?]))
}

/// The Terraria a release of tModLoader is made for. tModLoader loads no mod
/// built with one made for another.
/// <https://github.com/tModLoader/tModLoader/blob/1.4.4/patches/tModLoader/Terraria/Social/Base/SocialBrowserModule.cs>
fn terraria(version: [u32; 3]) -> &'static str {
    match version {
        version if version < [0, 12, 0] => "1.3",
        version if version < [2022, 10, 0] => "1.4.3",
        // Nearly every mod broke once more before tModLoader called it 1.4.4.
        version if version < [2023, 3, 85] => "an early 1.4.4",
        _ => "1.4.4",
    }
}

#[cfg(test)]
mod tests {
    use super::game;

    fn head(version: &str) -> Vec<u8> {
        let length = u8::try_from(version.len()).unwrap();
        [&b"TMOD"[..], &[length], version.as_bytes(), &[7; 20]].concat()
    }

    #[test]
    fn a_mod_is_for_the_terraria_of_the_tmodloader_that_built_it() {
        for (version, want) in [
            ("0.11.8.9", "1.3"),
            ("0.12", "1.4.3"),
            ("2022.9.47.87", "1.4.3"),
            ("2022.10.0.0", "an early 1.4.4"),
            ("2023.3.84.9", "an early 1.4.4"),
            ("2023.3.85.0", "1.4.4"),
            ("2026.10.3.1", "1.4.4"),
        ] {
            assert_eq!(game(&head(version)), Some(want), "{version}");
        }
    }

    #[test]
    fn what_is_no_tmod_says_nothing() {
        let whole = head("2024.5.3.0");
        for end in 0..15 {
            assert_eq!(game(&whole[..end]), None, "{end}");
        }
        assert_eq!(game(&whole[..15]), Some("1.4.4"));
        assert_eq!(game(b"PK\x03\x04 an archive with another name"), None);
        assert_eq!(game(&head("soon")), None);
    }
}
