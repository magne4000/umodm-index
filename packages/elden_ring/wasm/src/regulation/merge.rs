//! Row-level diff and ordered merge.
//!
//! A row is identified by its param name, its id, and its occurrence among
//! the rows of that id (0 for the first): Elden Ring params can hold several
//! rows with one id, and Smithbox's regulation auto-merge keys rows the same
//! way, by (ID, Index).

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{BinderFile, Error, FileContent, Param, Regulation, Row};

/// The record name of a row: `<ParamName>:<row id>` for the first row with
/// that id, `<ParamName>:<row id>#<n>` for the n-th further one (n ≥ 1).
/// `ParamName` is the member's file name without directory or `.param`
/// (e.g. `EquipParamWeapon:1000000`).
pub fn row_key(param: &str, id: i32, occurrence: usize) -> String {
    if occurrence == 0 {
        format!("{param}:{id}")
    } else {
        format!("{param}:{id}#{occurrence}")
    }
}

/// One row a mod adds, removes or changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowChange {
    /// [`row_key`] of the row.
    pub key: String,
    pub param: String,
    pub id: i32,
    /// Which of the rows with this id (0 = first, in stored order).
    pub occurrence: usize,
    pub kind: ChangeKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// The row is new; it carries the mod's row.
    Added(Row),
    /// The row's bytes or name differ; it carries the mod's row.
    Changed(Row),
    /// The mod's param lacks the row.
    Removed,
}

/// A row more than one mod changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub key: String,
    /// Indices into the `mods` slice, in order; the last one's change wins.
    pub mods: Vec<usize>,
    /// All of these mods leave the row in the same state.
    pub same_result: bool,
}

/// The outcome of [`merge`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Merged {
    pub regulation: Regulation,
    /// Sorted by param name, id and occurrence.
    pub conflicts: Vec<Conflict>,
}

type Key = (i32, usize);
/// (param name, id, occurrence) -> each changing mod's index and resulting
/// row (`None` = removed), in mod order.
type Touched = BTreeMap<(String, i32, usize), Vec<(usize, Option<Row>)>>;

/// Rows with their (id, occurrence) keys, in stored order.
fn keyed(rows: &[Row]) -> Vec<(Key, &Row)> {
    let mut seen: HashMap<i32, usize> = HashMap::new();
    rows.iter()
        .map(|row| {
            let n = seen.entry(row.id).or_insert(0);
            let key = (row.id, *n);
            *n += 1;
            (key, row)
        })
        .collect()
}

fn param_diff(name: &str, vanilla: Option<&Param>, modded: &Param, out: &mut Vec<RowChange>) {
    let change = |(id, occurrence): Key, kind| RowChange {
        key: row_key(name, id, occurrence),
        param: name.to_owned(),
        id,
        occurrence,
        kind,
    };
    let vanilla_rows = vanilla.map(|p| keyed(&p.rows)).unwrap_or_default();
    let by_key: HashMap<Key, &Row> = vanilla_rows.iter().copied().collect();
    let modded_rows = keyed(&modded.rows);
    for &(key, row) in &modded_rows {
        match by_key.get(&key) {
            None => out.push(change(key, ChangeKind::Added(row.clone()))),
            Some(&v) if v != row => out.push(change(key, ChangeKind::Changed(row.clone()))),
            Some(_) => {}
        }
    }
    let modded_keys: HashSet<Key> = modded_rows.iter().map(|&(k, _)| k).collect();
    for &(key, _) in &vanilla_rows {
        if !modded_keys.contains(&key) {
            out.push(change(key, ChangeKind::Removed));
        }
    }
}

/// The rows `modded` adds, removes or changes against `vanilla`, param by
/// param in `modded`'s binder order: first its added and changed rows in its
/// row order, then the vanilla rows it lacks in vanilla's order. A param
/// missing from `modded` yields no change (a mod cannot delete a param); a
/// param missing from `vanilla` yields its every row as added. Rows are
/// compared by bytes and name only: a param whose row size differs between
/// the two shows every row as changed ([`merge`] refuses such a mod).
pub fn diff(vanilla: &Regulation, modded: &Regulation) -> Vec<RowChange> {
    let mut out = Vec::new();
    for (name, param) in modded.params() {
        param_diff(name, vanilla.param(name), param, &mut out);
    }
    out
}

fn check_compatible(
    name: &str,
    vanilla: &Param,
    modded: &Param,
    mod_index: usize,
) -> Result<(), Error> {
    let incompatible = |detail| Error::Incompatible {
        param: name.to_owned(),
        mod_index,
        detail,
    };
    if vanilla.param_type != modded.param_type {
        return Err(incompatible(format!(
            "param type {} instead of {}",
            modded.param_type, vanilla.param_type
        )));
    }
    if let (Some(v), Some(m)) = (vanilla.row_size(), modded.row_size())
        && v != m
    {
        return Err(incompatible(format!("{m}-byte rows instead of {v}")));
    }
    Ok(())
}

/// Whether `modded` can be laid over `vanilla`: each param both have shares
/// its row size and param type ([`Error::Incompatible`] with `mod_index` 0
/// otherwise).
pub fn compatible(vanilla: &Regulation, modded: &Regulation) -> Result<(), Error> {
    for (name, param) in modded.params() {
        if let Some(v) = vanilla.param(name) {
            check_compatible(name, v, param, 0)?;
        }
    }
    Ok(())
}

/// Lays each mod's changes (its [`diff`] against `vanilla`) over `vanilla`
/// in slice order; for a row several mods change, the last one's state
/// wins, and the row is listed in [`Merged::conflicts`].
///
/// The result keeps vanilla's encryption IV, compression, binder header,
/// member order and each param's stored layout. Vanilla rows keep their
/// order; added rows go before the first vanilla row with a greater
/// (id, occurrence), so an id-sorted param stays sorted. A param only mods
/// have is appended, with the first such mod's member metadata.
///
/// Fails with [`Error::Incompatible`] when a mod's param has another row size
/// or param type than vanilla's.
pub fn merge(vanilla: &Regulation, mods: &[Regulation]) -> Result<Merged, Error> {
    let mut touched = Touched::new();
    let mut new_params: Vec<&BinderFile> = Vec::new();
    for (mod_index, m) in mods.iter().enumerate() {
        for file in &m.files {
            let (FileContent::Param(param), Some(name)) = (&file.content, file.param_name()) else {
                continue;
            };
            match vanilla.param(name) {
                Some(v) => check_compatible(name, v, param, mod_index)?,
                None if !new_params.iter().any(|f| f.param_name() == Some(name)) => {
                    new_params.push(file)
                }
                None => {}
            }
        }
        for change in diff(vanilla, m) {
            let row = match change.kind {
                ChangeKind::Added(row) | ChangeKind::Changed(row) => Some(row),
                ChangeKind::Removed => None,
            };
            touched
                .entry((change.param, change.id, change.occurrence))
                .or_default()
                .push((mod_index, row));
        }
    }

    let conflicts = touched
        .iter()
        .filter(|(_, by)| by.len() > 1)
        .map(|((param, id, occurrence), by)| Conflict {
            key: row_key(param, *id, *occurrence),
            mods: by.iter().map(|(m, _)| *m).collect(),
            same_result: by.windows(2).all(|w| w[0].1 == w[1].1),
        })
        .collect();

    // Final state per param: key -> Some(row) present, None removed.
    let mut finals: HashMap<String, BTreeMap<Key, Option<Row>>> = HashMap::new();
    for ((param, id, occurrence), mut by) in touched {
        let (_, row) = by.pop().expect("at least one change");
        finals
            .entry(param)
            .or_default()
            .insert((id, occurrence), row);
    }

    let mut regulation = vanilla.clone();
    for file in &mut regulation.files {
        let Some(name) = file.param_name() else {
            continue;
        };
        let Some(changes) = finals.remove(name) else {
            continue;
        };
        let FileContent::Param(param) = &mut file.content else {
            continue;
        };
        param.rows = apply(&param.rows, changes);
    }
    for template in new_params {
        let name = template.param_name().expect("collected as a param");
        let FileContent::Param(source) = &template.content else {
            unreachable!()
        };
        let mut param = source.clone();
        param.rows = finals
            .remove(name)
            .map(|c| apply(&[], c))
            .unwrap_or_default();
        regulation.files.push(BinderFile {
            content: FileContent::Param(param),
            ..template.clone()
        });
    }
    Ok(Merged {
        regulation,
        conflicts,
    })
}

/// Parses a [`row_key`]: (param, id, occurrence).
pub fn parse_key(key: &str) -> Option<(&str, i32, usize)> {
    let (param, row) = key.rsplit_once(':')?;
    let (id, occurrence) = match row.split_once('#') {
        Some((id, n)) => (id, n.parse().ok().filter(|&n: &usize| n >= 1)?),
        None => (row, 0),
    };
    Some((param, id.parse().ok()?, occurrence))
}

/// Gives `target` the rows `records` name ([`row_key`]s) as `source` has
/// them: a row `source` lacks goes, one `target` lacks is added, in the
/// order [`merge`] adds rows. A param only `source` has is appended with
/// those rows. Returns how many rows it set.
///
/// This is [`merge`] for one mod whose changed rows are known: with the
/// rows `diff(vanilla, source)` names, over `vanilla`, it gives what
/// `merge(vanilla, [source])` gives.
pub fn apply_records(
    target: &mut Regulation,
    source: &Regulation,
    records: &[String],
) -> Result<usize, Error> {
    let mut by_param: BTreeMap<&str, Vec<Key>> = BTreeMap::new();
    for record in records {
        let (param, id, occurrence) = parse_key(record)
            .ok_or_else(|| Error::Unsupported(format!("record {record:?} names no param row")))?;
        by_param.entry(param).or_default().push((id, occurrence));
    }
    for (name, keys) in by_param {
        let from = source.param(name);
        let rows: HashMap<Key, &Row> = from
            .map(|p| keyed(&p.rows).into_iter().collect())
            .unwrap_or_default();
        let changes: BTreeMap<Key, Option<Row>> = keys
            .into_iter()
            .map(|key| (key, rows.get(&key).map(|&row| row.clone())))
            .collect();
        let into = target.files.iter_mut().find_map(|f| match &mut f.content {
            FileContent::Param(p) if super::param_name(&f.name) == Some(name) => Some(p),
            _ => None,
        });
        match (into, from) {
            (Some(into), Some(from)) => {
                check_compatible(name, into, from, 0)?;
                into.rows = apply(&into.rows, changes);
            }
            (Some(into), None) => into.rows = apply(&into.rows, changes),
            (None, Some(_)) => {
                let template = source
                    .files
                    .iter()
                    .find(|f| f.param_name() == Some(name))
                    .expect("source has the param");
                let FileContent::Param(from) = &template.content else {
                    unreachable!()
                };
                let mut param = from.clone();
                param.rows = apply(&[], changes);
                target.files.push(BinderFile {
                    content: FileContent::Param(param),
                    ..template.clone()
                });
            }
            (None, None) => {
                return Err(Error::Unsupported(format!(
                    "no regulation has the param {name}"
                )));
            }
        }
    }
    Ok(records.len())
}

fn apply(vanilla: &[Row], changes: BTreeMap<Key, Option<Row>>) -> Vec<Row> {
    let vanilla_rows = keyed(vanilla);
    let vanilla_keys: HashSet<Key> = vanilla_rows.iter().map(|&(k, _)| k).collect();
    let mut added = changes
        .iter()
        .filter(|(k, _)| !vanilla_keys.contains(k))
        .filter_map(|(k, row)| row.as_ref().map(|r| (*k, r)))
        .peekable();
    let mut out = Vec::with_capacity(vanilla.len() + changes.len());
    for (key, row) in vanilla_rows {
        while let Some((_, r)) = added.next_if(|(k, _)| *k < key) {
            out.push(r.clone());
        }
        match changes.get(&key) {
            Some(Some(r)) => out.push(r.clone()),
            Some(None) => {}
            None => out.push(row.clone()),
        }
    }
    out.extend(added.map(|(_, r)| r.clone()));
    out
}
