//! `.pmu`: the conditions a mod adds to a game's plot, or replaces.

/// Reads each function: its name, `F` and a number, and its script.
pub fn read(text: &str) -> Result<Vec<(String, String)>, String> {
    const START: &str = "public function bool F";
    let mut functions: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(START) {
            let number = rest.split_once('(').map_or(rest, |(number, _)| number);
            // A number written any other way is another function's name.
            let known = number.parse::<i32>().ok().filter(|number| *number > 0);
            if known.is_none_or(|known| known.to_string() != number) {
                return Err(format!(
                    "F{number} is no condition: its number goes from 1 up"
                ));
            }
            functions.push((format!("F{number}"), String::new()));
        }
        if let Some((_, script)) = functions.last_mut() {
            script.push_str(line);
            script.push('\n');
        }
    }
    Ok(functions)
}
