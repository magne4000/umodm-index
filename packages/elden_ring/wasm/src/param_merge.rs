//! The `param_merge` transform: renders `Game/mod/regulation.bin`, the
//! regulation Mod Engine 3 serves the game, one `merge_package` at a time.
//!
//! Each merge gives the file the rows its records name as the mod's
//! regulation.bin has them, over what the file holds so far: the merges
//! before it, or, for the first, the installation's `Game/regulation.bin`
//! (the plane's `transform_inputs`). The records are the rows the mod adds,
//! changes or removes against the installation's regulation, which the format
//! read when it staged the mod, and reads again when a game update changes
//! that regulation. When two mods change one row, the plan orders their
//! merges so the winner comes last: its row replaces the earlier one's
//! (the plane's `record_collision`). A row is keyed by its param, id and
//! occurrence among the rows of that id. The result keeps the installation's
//! encryption IV, compression and binder header.
//!
//! Taking the records rather than comparing the mod with the installation's
//! regulation again spares a third decode: a call decodes the mod's
//! regulation and the file, and encodes the file, within umodm's fuel cap.

use serde::Deserialize;

use crate::mod_folder::{BASE, ROOTS};
use crate::regulation::{self, Regulation};

/// The fields of a `merge_package` effect the merge needs (SPEC §7).
#[derive(Debug, Deserialize)]
pub struct Effect {
    pub kind: String,
    #[serde(default)]
    pub src: String,
    #[serde(default)]
    pub records: Vec<String>,
    /// The members that hold the records; empty for every member.
    #[serde(default)]
    pub members: Vec<String>,
}

/// The mod's regulation among the inputs: the member the effect names,
/// else its mod folder's `regulation.bin` (the format's [`ROOTS`]).
fn mod_regulation<'i>(effect: &Effect, inputs: &'i [(&str, &[u8])]) -> Result<&'i [u8], String> {
    let member = |path: &str| {
        inputs.iter().find_map(|(name, bytes)| {
            let rest = name.strip_prefix(effect.src.as_str())?.strip_prefix(':')?;
            rest.eq_ignore_ascii_case(path).then_some(*bytes)
        })
    };
    match effect.members.as_slice() {
        [] => ROOTS
            .iter()
            .find_map(|root| match *root {
                "" => member("regulation.bin"),
                root => member(&format!("{root}/regulation.bin")),
            })
            .ok_or_else(|| format!("regulation.bin is missing from {}", effect.src)),
        [only] => member(only).ok_or_else(|| format!("{only} is missing from {}", effect.src)),
        more => Err(format!(
            "a merge names one regulation.bin, not {}: {}",
            more.len(),
            more.join(", ")
        )),
    }
}

fn decoded(which: &str, bytes: &[u8]) -> Result<Regulation, String> {
    regulation::decode(bytes)
        .map_err(|error| format!("{which} is damaged or not supported: {error}"))
}

/// Applies one `merge_package` effect: `prior`, the target's bytes, none
/// before the first merge; `inputs`, the mod's members and the plane's
/// `transform_inputs`, by name. Returns the target's bytes and the number of
/// rows merged.
pub fn apply(
    effect: &Effect,
    prior: Option<&[u8]>,
    inputs: &[(&str, &[u8])],
) -> Result<(Vec<u8>, usize), String> {
    if effect.kind != "merge_package" {
        return Err(format!("param_merge cannot apply a {}", effect.kind));
    }
    let modded = decoded(
        &format!("{}'s regulation.bin", effect.src),
        mod_regulation(effect, inputs)?,
    )?;
    let mut target = match prior {
        Some(prior) => decoded("Game/mod/regulation.bin", prior)?,
        None => {
            let base = inputs
                .iter()
                .find_map(|(name, bytes)| (*name == BASE).then_some(*bytes))
                .ok_or("Game/regulation.bin is missing from the game")?;
            decoded("the game's Game/regulation.bin", base)?
        }
    };
    let rows = regulation::apply_records(&mut target, &modded, &effect.records)
        .map_err(|error| format!("{}'s regulation.bin: {error}", effect.src))?;
    let bytes = regulation::encode(&target).map_err(|error| error.to_string())?;
    Ok((bytes, rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    fn effect(src: &str, records: &[&str], members: &[&str]) -> Effect {
        Effect {
            kind: "merge_package".into(),
            src: src.into(),
            records: records.iter().map(|r| (*r).to_owned()).collect(),
            members: members.iter().map(|m| (*m).to_owned()).collect(),
        }
    }

    #[test]
    fn two_merges_lay_both_mods_rows_over_the_base() {
        let base = fixture::base_bytes();
        let a = fixture::case_mod_bytes(fixture::RANDOMIZER);
        let b = fixture::case_mod_bytes(fixture::OVERHAUL);
        let inputs_a = [("randomizer:regulation.bin", &a[..]), (BASE, &base[..])];
        let inputs_b = [("overhaul:mod/regulation.bin", &b[..]), (BASE, &base[..])];
        let (first, n) = apply(
            &effect(
                "randomizer",
                &["EquipParamWeapon:1000"],
                &["regulation.bin"],
            ),
            None,
            &inputs_a,
        )
        .unwrap();
        assert_eq!(n, 1);
        // No members named: the mod folder's regulation.bin.
        let (second, _) = apply(
            &effect(
                "overhaul",
                &["EquipParamWeapon:3000", "SpEffectParam:10"],
                &[],
            ),
            Some(&first),
            &inputs_b,
        )
        .unwrap();
        assert_eq!(second, fixture::merged_bytes());

        let merged = regulation::decode(&second).unwrap();
        let weapons = merged.param("EquipParamWeapon").unwrap();
        assert_eq!(weapons.rows[0].data, vec![0xA1; 8], "randomizer's row");
        assert_eq!(weapons.rows[1].data, vec![2; 8], "the base's row");
        assert_eq!(weapons.rows[2].data, vec![0xB3; 8], "overhaul's row");
        assert_eq!(merged.iv, fixture::base().iv);
    }

    #[test]
    fn only_the_rows_the_records_name_merge() {
        let base = fixture::base_bytes();
        let a = fixture::case_mod_bytes(fixture::OVERHAUL);
        let inputs = [("overhaul:regulation.bin", &a[..]), (BASE, &base[..])];
        let (bytes, n) = apply(
            &effect("overhaul", &["SpEffectParam:10"], &[]),
            None,
            &inputs,
        )
        .unwrap();
        assert_eq!(n, 1);
        let merged = regulation::decode(&bytes).unwrap();
        assert_eq!(
            merged.param("SpEffectParam").unwrap().rows[0].data,
            vec![0xB0; 12]
        );
        assert_eq!(
            merged.param("EquipParamWeapon").unwrap().rows[2].data,
            vec![3; 8],
            "a row the records do not name stays the base's"
        );
    }

    #[test]
    fn missing_inputs_refuse() {
        let base = fixture::base_bytes();
        let a = fixture::case_mod_bytes(fixture::RANDOMIZER);
        let inputs = [("randomizer:regulation.bin", &a[..]), (BASE, &base[..])];
        let no_base = apply(
            &effect("randomizer", &["EquipParamWeapon:1000"], &[]),
            None,
            &inputs[..1],
        );
        let missing = "Game/regulation.bin is missing from the game";
        assert_eq!(no_base.unwrap_err(), missing);
        let other = apply(&effect("overhaul", &[], &[]), None, &inputs);
        assert_eq!(
            other.unwrap_err(),
            "regulation.bin is missing from overhaul"
        );
        let bad = apply(
            &effect("randomizer", &["EquipParamWeapon"], &[]),
            None,
            &inputs,
        );
        assert!(bad.unwrap_err().contains("names no param row"));
        let patch = Effect {
            kind: "patch_data".into(),
            ..effect("randomizer", &[], &[])
        };
        assert!(apply(&patch, None, &inputs).is_err());
    }
}
