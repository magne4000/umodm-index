//! Versions of the game, as the game reads them in a `mod.info` and in the name of
//! a mod's folder (`zombie.core.GameVersion` and
//! `zombie.ZomboidFileSystem.getGameVersionIntFromName`, 42.23).

/// The first build whose mods have a folder for each version of the game.
pub const BUILD_42: Version = Version::new(42, 0, 0);

/// The patch that stands for any, where the game or an author gives a last version
/// without one.
const ANY_PATCH: u32 = 99;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// Reads `42.13`, `42.13.1` or `42.13.1-RC1`, the patch being `patch` when it
    /// is left out. `None`: the game refuses it, and the mod with it.
    pub fn parse(text: &str, patch: u32) -> Option<Self> {
        let suffix = |c: char| !(c.is_ascii_digit() || c == '.');
        let end = text.find(suffix).unwrap_or(text.len());
        let (numbers, rest) = text.split_at(end);
        let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '.' | '-');
        let starts = |c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '+' | '-');
        if !(rest.is_empty() || rest.starts_with(starts) && rest.chars().all(word)) {
            return None;
        }
        let parts: Option<Vec<u32>> = numbers.split('.').map(|part| part.parse().ok()).collect();
        match parts?[..] {
            [major, minor @ 0..=999] => Some(Self::new(major, minor, patch)),
            [major, minor @ 0..=999, patch @ 0..=999] => Some(Self::new(major, minor, patch)),
            _ => None,
        }
    }

    /// The version a mod's folder `name` is for, such as `42` or `42.13`: only its
    /// first two numbers count. `None` for any other folder.
    pub fn of_folder(name: &str) -> Option<Self> {
        let mut parts = name.split('.').map(|part| part.trim().parse().unwrap_or(0));
        let major = parts.next()?;
        let minor: u32 = parts.next().unwrap_or(0);
        let version = Self::new(major, minor.min(999), 0);
        (version >= BUILD_42).then_some(version)
    }

    /// The version without its patch.
    pub fn minor_only(self) -> Self {
        Self { patch: 0, ..self }
    }

    /// For people: `42.13`, or `42` for the first of a build.
    fn text(self) -> String {
        let Self {
            major,
            minor,
            patch,
        } = self;
        match (minor, patch) {
            (0, 0) => major.to_string(),
            (_, 0 | ANY_PATCH..) => format!("{major}.{minor}"),
            _ => format!("{major}.{minor}.{patch}"),
        }
    }
}

/// The versions from `min` to `max`, for people. One of them is there.
pub fn span(min: Option<Version>, max: Option<Version>) -> String {
    match (min, max) {
        (Some(min), Some(max)) if min == max.minor_only() && max.patch >= ANY_PATCH => max.text(),
        (Some(min), Some(max)) if min == max => max.text(),
        (Some(min), Some(max)) => format!("{} to {}", min.text(), max.text()),
        (Some(min), None) => format!("{} or newer", min.text()),
        (None, Some(max)) => format!("{} or older", max.text()),
        (None, None) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_reads_as_the_game_reads_it() {
        let parse = |text| Version::parse(text, 999);
        assert_eq!(parse("42.13"), Some(Version::new(42, 13, 999)));
        assert_eq!(parse("42.13.1"), Some(Version::new(42, 13, 1)));
        assert_eq!(parse("42.23.0-RC1"), Some(Version::new(42, 23, 0)));
        for refused in ["42", "42.", "42.x", "42.1.2.3", "42.13 beta", "", "42.1000"] {
            assert_eq!(parse(refused), None, "{refused:?}");
        }
        let folder = |name| Version::of_folder(name).map(|v| (v.major, v.minor));
        assert_eq!(folder("42"), Some((42, 0)));
        assert_eq!(folder("42.13.1"), Some((42, 13)));
        for other in ["common", "media", "41", "My Mod 42", "42b"] {
            assert_eq!(folder(other), None, "{other:?}");
        }
    }

    #[test]
    fn a_span_of_versions_reads_as_people_write_it() {
        let v = |minor, patch| Some(Version::new(42, minor, patch));
        assert_eq!(span(v(13, 0), v(21, 999)), "42.13 to 42.21");
        assert_eq!(span(v(13, 0), v(13, 99)), "42.13");
        assert_eq!(span(v(24, 0), None), "42.24 or newer");
        assert_eq!(span(v(0, 0), None), "42 or newer");
        assert_eq!(span(None, v(20, 1)), "42.20.1 or older");
    }
}
