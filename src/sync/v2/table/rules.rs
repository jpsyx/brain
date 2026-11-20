//! The task store's domain rules on a table the adapter is about to write
//! (plan unit M3.3, steps 5, 7 and 8), each one the rule the legacy merge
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
use crate::sync::csv_sync::prepare_project_metadata;

/// Applies, in order: the habit duplicate rule (habits only), display-ID
/// reconciliation with a floor of the highest display number in `table` or
/// in `history_ids`, and the relationship rewrite for every renumbered ID.
/// `current` is the file before the write. Returns the highest display
/// number seen, which the ID counter must pass.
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
        dedupe_habit_occurrences(&mut resolved);
        keep_identities(&mut resolved);
    }
    reconcile(&mut resolved, floor);
    *table = emit_final_references(&resolved);
    floor.max(maximum_display_number(&[table]))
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
    let local = fs::read_to_string(&path)
        .ok()
        .and_then(|text| parse_counter(&text));
    let Some(value) = reconcile_counter_value(local, None, top.saturating_add(1)) else {
        return;
    };
    if local == Some(value) {
        return;
    }
    if let Err(error) = atomic::replace(&path, format!("{value}\n").as_bytes()) {
        log(format!(
            "sync: raising the ID counter {} failed: {error}",
            kind.counter()
        ));
    }
}

/// Regenerates the `tasks` list of every project's `.METADATA.json` under
/// `projects/` and `archive/projects/` from `written` and the store's other
/// table. Both tables name projects, so nothing is regenerated while the
/// other one does not parse.
pub(super) fn regenerate_projects(root: &Path, kind: TableKind, written: &Table) {
    let sibling = match layout::load(root, kind.sibling()) {
        Ok(Some(file)) => file.table,
        Ok(None) => layout::Layout::empty(kind.sibling()).table,
        Err(error) => {
            log(format!(
                "sync: project task lists not regenerated, {} is unreadable: {error}",
                kind.sibling().file()
            ));
            return;
        }
    };
    let updates = match prepare_project_metadata(root, &[written.clone(), sibling]) {
        Ok(updates) => updates,
        Err(error) => {
            log(format!(
                "sync: project task lists not regenerated: {error:#}"
            ));
            return;
        }
    };
    for update in updates.iter().filter(|update| update.changed()) {
        if let Err(error) = atomic::replace(update.path(), update.after()) {
            log(format!(
                "sync: writing {} failed: {error}",
                update.path().display()
            ));
        }
    }
}
