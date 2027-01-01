//! What mods ask the player to add to the game's own settings files, by hand:
//! `input.settings.part.txt`, a whole `input.settings`, `add_into_user.settings.txt`.

use std::collections::HashSet;

/// The keys of the player's.
pub const KEYS: &str = "userdata:input.settings";
/// The rest of his settings: the game has one file for DirectX 11 and one for 12, of
/// which there is only that of the renderer he has used.
pub const OPTIONS: [&str; 2] = ["userdata:user.settings", "userdata:dx12user.settings"];

/// What a file of a mod's sets, each a line `[<section>] <key>=<value>`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Said {
    pub keys: Vec<String>,
    pub options: Vec<String>,
}

/// What the file `name` of a mod's, whose text is `text`, asks to add to the settings.
/// `own` is what the game's own files of keys say: a whole `input.settings` repeats it.
pub fn said(name: &str, text: &str, own: &[String]) -> Said {
    let name = name.to_ascii_lowercase();
    let known: HashSet<String> = { own.iter() }
        .flat_map(|text| lines(text))
        .map(|line| told_by(&line))
        .collect();
    let (keys, rest): (Vec<Line<'_>>, Vec<_>) = lines(text).partition(Line::is_key);
    let keys = keys
        .into_iter()
        .filter(|line| !known.contains(&told_by(line)));
    // A whole file has the modder's own resolution, and all else he chose.
    let is_whole = OPTIONS
        .iter()
        .any(|file| file.ends_with(&format!(":{name}")));
    let is_told = name.contains("user.settings") && !is_whole;
    let rest = rest.into_iter().filter(|_| is_told);
    Said {
        keys: keys.map(|line| line.to_string()).collect(),
        options: rest.map(|line| line.to_string()).collect(),
    }
}

/// A key and its value in a section.
#[derive(Debug)]
struct Line<'t> {
    section: &'t str,
    key: &'t str,
    value: &'t str,
}

impl std::fmt::Display for Line<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}={}", self.section, self.key, self.value)
    }
}

impl Line<'_> {
    /// Whether it says what a key does: `IK_F7=(Action=OpenMenu)`.
    fn is_key(&self) -> bool {
        let starts = self
            .key
            .get(..3)
            .is_some_and(|start| start.eq_ignore_ascii_case("IK_"));
        starts && self.value.starts_with('(') && self.value.ends_with(')')
    }
}

/// `line` as two are compared: blanks and case say nothing.
fn told_by(line: &Line<'_>) -> String {
    let text = line.to_string().to_ascii_lowercase();
    text.split_whitespace().collect()
}

/// The lines of `text` that set something, in the sections they are in.
fn lines(text: &str) -> impl Iterator<Item = Line<'_>> {
    let mut section = "";
    text.lines().filter_map(move |line| {
        let line = line.trim();
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            section = name.trim();
            return None;
        }
        let (key, value) = line.split_once('=')?;
        let (key, value) = (key.trim(), value.trim());
        let is_name = |c: char| c.is_ascii_alphanumeric() || "_-.#".contains(c);
        let is_key = !key.is_empty() && key.chars().all(is_name);
        (is_key && !section.is_empty() && !value.is_empty()).then_some(Line {
            section,
            key,
            value,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{Said, said};

    #[test]
    fn keys_are_told_wherever_they_are() {
        let text = "Paste this in input.settings:\r\n\r\n[Exploration]\r\n\
                    IK_F7=(Action=OpenHats)\r\n; IK_F8=(Action=No)\r\nIK_F9 = (Action=Hat, State=Duration)\r\n\
                    [Horse]\r\n";
        let told = said("Readme - Keys.txt", text, &[]);
        assert_eq!(
            told.keys,
            [
                "[Exploration] IK_F7=(Action=OpenHats)",
                "[Exploration] IK_F9=(Action=Hat, State=Duration)",
            ]
        );
        assert!(told.options.is_empty());
    }

    #[test]
    fn a_whole_file_adds_what_the_game_s_own_has_not() {
        let own = "[Exploration]\nVersion=26\nIK_W=(Action=MoveForward)\nIK_A=(Action=GI_AxisLeftX,State=Axis,Value=-1)\n";
        let whole = own.replace("(Action=GI", "(Action= GI")
            + "IK_F7=(Action=OpenHats)\n[Hats]\nIK_W=(Action=MoveForward)\n";
        let told = said("input.settings", &whole, &[own.to_owned()]);
        assert_eq!(
            told.keys,
            [
                "[Exploration] IK_F7=(Action=OpenHats)",
                "[Hats] IK_W=(Action=MoveForward)"
            ]
        );
        assert!(told.options.is_empty());
    }

    #[test]
    fn options_come_from_a_part_never_from_a_whole_file() {
        let text = "[Hats]\nSize=3\nOn=true\n";
        let told = said("add_into_User.Settings.txt", text, &[]);
        assert_eq!(told.options, ["[Hats] Size=3", "[Hats] On=true"]);
        assert_eq!(
            said("dx12user.settings.part.txt", text, &[]).options.len(),
            2
        );
        assert_eq!(said("dx12user.settings", text, &[]), Said::default());
        assert_eq!(said("changes.txt", text, &[]), Said::default());
    }
}
