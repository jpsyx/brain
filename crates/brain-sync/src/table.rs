//! Documents (plan contract 5.9, design 4.2 and 4.6): files a
//! [`TableAdapter`] claims.
//!
//! The engine sees a document as cells, never as a file: a table's cells are `Row` targets with `Value::Present` and `Field`
//! targets with `Value::Text`; a metadata document's cells are `Meta`
//! targets with `Value::Text`.
//!
//! This module holds the adapter contract and the pure rules over cells:
//! the cell diff capture records, and the cells a document's candidates
//! want on disk (contract 5.3, "Rows").

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use crate::model::{RelPath, Target, Value};
use crate::register::{Candidate, winner};

mod replace;

pub use replace::{remove_if_unchanged, replace_if_unchanged, replace_if_unchanged_dated};

/// A document's content: one value per target.
pub type Cells = BTreeMap<Target, Value>;

/// What a document's history knows, for an adapter's domain rules.
pub trait TableHistory {
    /// Every text value ever known for this field name in the document,
    /// across all replicas.
    fn texts(&self, field: &str) -> Vec<String>;
}

/// Why an adapter could not read or write a document.
#[derive(Debug)]
pub enum TableError {
    /// The file does not parse. It is reported and never overwritten.
    Invalid(String),
    /// The store's lock is held elsewhere. Tried again later.
    Busy,
    Io(std::io::Error),
}

impl fmt::Display for TableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(why) => write!(f, "the table is invalid: {why}"),
            Self::Busy => f.write_str("the table's store is busy"),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for TableError {}

impl From<std::io::Error> for TableError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// Reads and writes one kind of document.
pub trait TableAdapter: Send {
    fn claims(&self, path: &RelPath) -> bool;
    /// `None` when the file does not exist.
    fn read(&self, root: &Path, path: &RelPath) -> Result<Option<Cells>, TableError>;
    /// Under the store's own lock: read the current cells, call `decide` with
    /// them, write what it returns, apply the store's domain rules, and
    /// return the cells as finally written. Writing an empty map removes the
    /// file, except a table whose absence `read` calls invalid, which keeps a
    /// file with no rows. The write is atomic: on an error the file is as it
    /// was. A file that no longer holds what was read is never replaced:
    /// the write answers `Busy` ([`replace_if_unchanged`]).
    fn write(
        &self,
        root: &Path,
        path: &RelPath,
        history: &dyn TableHistory,
        decide: &mut dyn FnMut(&Cells) -> Result<Cells, TableError>,
    ) -> Result<Cells, TableError>;
}

/// The adapter that claims `path`, if any.
pub(crate) fn adapter_for<'a>(
    adapters: &'a [Box<dyn TableAdapter>],
    path: &RelPath,
) -> Option<&'a dyn TableAdapter> {
    adapters
        .iter()
        .find(|adapter| adapter.claims(path))
        .map(AsRef::as_ref)
}

/// The `Row` target a `Field` belongs to.
pub(crate) fn row_of(target: &Target) -> Option<Target> {
    match target {
        Target::Field { table, row, .. } => Some(Target::Row {
            table: table.clone(),
            row: row.clone(),
        }),
        _ => None,
    }
}

/// True when `field` is a `Field` of the row `row`.
pub(crate) fn in_row(field: &Target, row: &Target) -> bool {
    row_of(field).as_ref() == Some(row)
}

/// The changes from the cells last known on disk (`disk`, which may hold
/// `Deleted` values) to `current`: each cell that is new or has another
/// value, and each cell that is gone as `Deleted`, except a `Field` whose
/// row is gone too, which emits nothing (the row's tombstone covers it).
pub(crate) fn diff(disk: &Cells, current: &Cells) -> Vec<(Target, Value)> {
    let targets: BTreeSet<&Target> = disk.keys().chain(current.keys()).collect();
    let mut out = Vec::new();
    for target in targets {
        let now = current.get(target).unwrap_or(&Value::Deleted);
        if disk.get(target).unwrap_or(&Value::Deleted) == now {
            continue;
        }
        let row_gone = row_of(target).is_some_and(|row| !current.contains_key(&row));
        if *now == Value::Deleted && row_gone {
            continue;
        }
        out.push((target.clone(), now.clone()));
    }
    out
}

/// The cells of `disk` that are on disk: not `Deleted`, and for a `Field`,
/// in a row that is present.
pub(crate) fn on_disk(disk: &Cells) -> Cells {
    disk.iter()
        .filter(|(target, value)| {
            **value != Value::Deleted
                && row_of(target).is_none_or(|row| disk.get(&row) == Some(&Value::Present))
        })
        .map(|(target, value)| (target.clone(), value.clone()))
        .collect()
}

/// True when `target` is a field `asked` left out that `written` holds as
/// empty text, as an adapter whose rows all carry the same columns fills
/// it (contract 5.9). That is no edit: published, it would override a value
/// this replica has not seen.
pub(crate) fn filled(target: &Target, asked: &Cells, written: &Cells) -> bool {
    matches!(target, Target::Field { .. })
        && !asked.contains_key(target)
        && written.get(target) == Some(&Value::Text(String::new()))
}

/// The cells of `written` that are fills of `asked` (see [`filled`]).
pub(crate) fn fills(asked: &Cells, written: &Cells) -> Cells {
    written
        .iter()
        .filter(|(target, _)| filled(target, asked, written))
        .map(|(target, value)| (target.clone(), value.clone()))
        .collect()
}

/// True when the cells on disk (`have`, from [`on_disk`]) are what the
/// candidates want (`want`, from [`desired`]), apart from fills no
/// candidate knows: a fill is the adapter's, never a reason to write.
pub(crate) fn agrees(
    want: &Cells,
    have: &Cells,
    candidates: &BTreeMap<Target, Vec<Candidate>>,
) -> bool {
    let mut matched = 0;
    for (target, value) in have {
        if filled(target, want, have) && !candidates.contains_key(target) {
            continue;
        }
        if want.get(target) != Some(value) {
            return false;
        }
        matched += 1;
    }
    matched == want.len()
}

/// The cells a document's candidates want on disk (contract 5.3, "Rows"):
/// a visible row's `Row: Present` and each of its fields whose winner is
/// `Text`, and each `Meta` key whose winner is `Text`.
pub(crate) fn desired(candidates: &BTreeMap<Target, Vec<Candidate>>) -> Cells {
    let visible = visible_rows(candidates);
    let mut out = Cells::new();
    for row in &visible {
        out.insert(row.clone(), Value::Present);
    }
    for (target, held) in candidates {
        let Some(best) = winner(held) else {
            continue;
        };
        let Value::Text(_) = best.value else {
            continue;
        };
        let wanted = match target {
            Target::Field { .. } => row_of(target).is_some_and(|row| visible.contains(&row)),
            Target::Meta { .. } => true,
            Target::File(_) | Target::Row { .. } => false,
        };
        if wanted {
            out.insert(target.clone(), best.value.clone());
        }
    }
    out
}

/// The rows of `candidates` that are visible: the `Row` winner is
/// `Present`, or it is `Deleted` and some field of the row has a winner
/// whose `at` is later than the deletion's.
pub(crate) fn visible_rows(candidates: &BTreeMap<Target, Vec<Candidate>>) -> BTreeSet<Target> {
    let fields = fields_by_row(candidates);
    candidates
        .iter()
        .filter(|(target, held)| match target {
            Target::Row { table, row } => row_visible(held, fields.get(&(table, row.as_str()))),
            _ => false,
        })
        .map(|(target, _)| target.clone())
        .collect()
}

/// True when a row whose `Row` target has the candidates `held` and whose
/// fields are `fields` is visible (the row rule).
pub(crate) fn row_visible(held: &[Candidate], fields: Option<&RowFields<'_>>) -> bool {
    winner(held).is_some_and(|best| match best.value {
        Value::Present => true,
        Value::Deleted => fields
            .and_then(|fields| fields.newest)
            .is_some_and(|newest| newest.at > best.at),
        Value::Text(_) | Value::Blob { .. } => false,
    })
}

/// What the fields of one row hold, for the row rule and row conflicts.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RowFields<'a> {
    /// The greatest `(at, replica, rev)` among the fields' winners.
    pub newest: Option<&'a Candidate>,
    /// Each field's winner, by field target.
    pub winners: Vec<(&'a Target, &'a Candidate)>,
    /// Every candidate of every field.
    pub all: Vec<&'a Candidate>,
}

/// The fields of each row of a document's candidates, keyed by table and
/// row, in one pass over the map: no target is built or compared per row.
pub(crate) fn fields_by_row(
    candidates: &BTreeMap<Target, Vec<Candidate>>,
) -> BTreeMap<(&RelPath, &str), RowFields<'_>> {
    let mut out: BTreeMap<(&RelPath, &str), RowFields<'_>> = BTreeMap::new();
    for (target, held) in candidates {
        let Target::Field { table, row, .. } = target else {
            continue;
        };
        let fields = out.entry((table, row.as_str())).or_default();
        fields.all.extend(held);
        if let Some(best) = winner(held) {
            fields.winners.push((target, best));
            let newer = fields.newest.is_none_or(|newest| {
                (best.at, best.replica, best.rev) > (newest.at, newest.replica, newest.rev)
            });
            if newer {
                fields.newest = Some(best);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
