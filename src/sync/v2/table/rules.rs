//! The task store's domain rules on a table the adapter is about to write
//! (plan unit M3.3, steps 5 and 7), each one the rule the legacy merge
//! already uses, called rather than copied.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::{TableKind, atomic, layout};
use crate::logging::log;
use crate::sync::counters::{parse_counter, reconcile_counter_value};
use crate::sync::csv_merge::{
    REFERENCE_COLUMNS, Table, dedupe_habit_occurrences, display_identities, display_number,
    emit_final_references, maximum_display_number, reconcile, resolve_references_with,
};

/// Applies, in order: the habit duplicate rule (habits only), display-ID
/// reconciliation with a floor of the highest display number in `table` or
/// in `history_ids`, and the relationship rewrite for every renumbered ID.
/// The first two act only on rows this write brings together
/// ([`brought_together`]). `current` is the file before the write. Returns
/// the highest display number seen, which the ID counter must pass.
pub(super) fn apply(
    kind: TableKind,
    table: &mut Table,
    current: &Table,
    history_ids: &[String],
) -> u32 {
    let floor = history_ids
        .iter()
        .filter_map(|id| display_number(id))
        .chain([maximum_display_number(&[table])])
        .max()
        .unwrap_or(0);
    let mut resolved = resolve_by_side(table, current);
    if kind == TableKind::Habits {
        brought_together(&mut resolved, current, &["task_name", "due_date"], |part| {
            dedupe_habit_occurrences(part);
        });
        keep_identities(&mut resolved);
    }
    brought_together(&mut resolved, current, &["task_id"], |part| {
        reconcile(part, floor);
    });
    *table = emit_final_references(&resolved);
    floor.max(maximum_display_number(&[table]))
}

/// Applies `rule` to the rows that share their cells in `columns` with
/// another row only because this write brings them together: groups holding
/// a row the current file already held with those cells and a row that
/// arrives with them (a new row, or one whose cells there changed). The rule
/// then sees every row of such a group and nothing else. A row whose cells
/// in `columns` are all empty, a task without a display ID or a habit row
/// with neither a name nor a due date, shares them with no row and is never
/// reworked.
///
/// Plan unit M6.7d: a group whose rows all arrive together came that way
/// from the Mac that wrote the file, which keeps it as it is, as does one
/// the file already held. Reworking either here would make this Mac's file
/// differ from that Mac's and publish an edit nobody made; the Macs whose
/// own rows collide resolve the collision, and the others receive it.
fn brought_together(
    table: &mut Table,
    current: &Table,
    columns: &[&str],
    rule: impl FnOnce(&mut Table),
) {
    let key = |of: &Table, values: &[String]| -> Vec<String> {
        columns
            .iter()
            .map(|column| value(of, values, column).to_owned())
            .collect()
    };
    let mut sides: BTreeMap<Vec<String>, (bool, bool)> = BTreeMap::new();
    for (row, values) in &table.rows {
        let cells = key(table, values);
        if cells.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        let held = current
            .rows
            .get(row)
            .is_some_and(|before| key(current, before) == cells);
        let side = sides.entry(cells).or_default();
        if held {
            side.0 = true;
        } else {
            side.1 = true;
        }
    }
    let rows: BTreeMap<String, Vec<String>> = table
        .rows
        .iter()
        .filter(|(_, values)| sides.get(&key(table, values)) == Some(&(true, true)))
        .map(|(row, values)| (row.clone(), values.clone()))
        .collect();
    if rows.is_empty() {
        return;
    }
    for row in rows.keys() {
        table.rows.remove(row);
    }
    let mut part = Table {
        header: table.header.clone(),
        rows,
        schema_status: table.schema_status,
    };
    rule(&mut part);
    table.rows.extend(part.rows);
}

/// Sets each row's `task_uuid` cell to its key. The habit rule folds a
/// duplicate's cells into the surviving row, its `task_uuid` cell included,
/// and the survivor keeps its own identity.
fn keep_identities(table: &mut Table) {
    let Some(index) = table.column(layout::KEY) else {
        return;
    };
    for (row, values) in &mut table.rows {
        if let Some(cell) = values.get_mut(index) {
            cell.clone_from(row);
        }
    }
}

/// Turns each display reference into a reference to the row it was written
/// against. Two rows may hold one display ID only when one of them arrived
/// from another Mac, so a reference cell the current file already held
/// names the row the current file gave that ID, and any other reference
/// names the row the ID arrived with.
fn resolve_by_side(table: &Table, current: &Table) -> Table {
    let (local, incoming): (BTreeMap<_, _>, BTreeMap<_, _>) = table
        .rows
        .iter()
        .map(|(row, values)| (row.clone(), values.clone()))
        .partition(|(row, values)| references_unchanged(table, current, row, values));
    let part = |rows| Table {
        header: table.header.clone(),
        rows,
        schema_status: table.schema_status,
    };
    let mut out = resolve_references_with(&part(local), &display_identities(current));
    out.rows.extend(
        resolve_references_with(&part(incoming), &incoming_identities(table, current)).rows,
    );
    out
}

/// The cell of `values` in `column`, empty when the table has no such
/// column.
fn value<'a>(table: &Table, values: &'a [String], column: &str) -> &'a str {
    table
        .column(column)
        .and_then(|index| values.get(index))
        .map_or("", String::as_str)
}

/// True when `current` holds `row` with the same reference cells.
fn references_unchanged(table: &Table, current: &Table, row: &str, values: &[String]) -> bool {
    current.rows.get(row).is_some_and(|before| {
        REFERENCE_COLUMNS
            .iter()
            .all(|column| value(table, values, column) == value(current, before, column))
    })
}

/// Each display ID of `table` and the row that holds it, preferring a row
/// whose ID arrived with this write over one the current file gave it.
fn incoming_identities(table: &Table, current: &Table) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, (bool, String)> = BTreeMap::new();
    for (row, values) in &table.rows {
        let display = value(table, values, "task_id").trim();
        if display.is_empty() {
            continue;
        }
        let arrived = current
            .rows
            .get(row)
            .is_none_or(|before| value(current, before, "task_id").trim() != display);
        match out.get(display) {
            Some((true, _)) => {}
            Some((false, _)) if !arrived => {}
            _ => {
                out.insert(display.to_owned(), (arrived, row.clone()));
            }
        }
    }
    out.into_iter()
        .map(|(display, (_, row))| (display, row))
        .collect()
}

/// Raises `kind`'s ID counter to at least one past `top`, keeping a higher
/// value.
pub(super) fn raise_counter(root: &Path, kind: TableKind, top: u32) {
    let path = root.join(kind.counter());
    let read = match fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            log(format!(
                "sync: the ID counter {} is unreadable: {error}; treating it as absent",
                kind.counter()
            ));
            None
        }
    };
    let local = read
        .as_deref()
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .and_then(parse_counter);
    let Some(value) = reconcile_counter_value(local, None, top.saturating_add(1)) else {
        return;
    };
    if local == Some(value) {
        return;
    }
    if let Err(error) = atomic::replace(&path, read.as_deref(), format!("{value}\n").as_bytes()) {
        log(format!(
            "sync: raising the ID counter {} failed: {error}",
            kind.counter()
        ));
    }
}
