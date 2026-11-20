//! A task CSV as the adapter sees it: the parsed table beside the file's own
//! row order and bytes, and the conversions between it and cells.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io;
use std::path::Path;

use brain_sync::table::{Cells, TableError};
use brain_sync::{RelPath, Target, Value};

use super::TableKind;
use crate::sync::csv_merge::{self, SchemaStatus, Table};
use crate::sync::csv_sync::TASK_SCHEMA;

/// The row key column. Every other column is a field.
pub(super) const KEY: &str = "task_uuid";

/// One table file.
pub(super) struct Layout {
    pub(super) table: Table,
    /// Row keys in file order.
    pub(super) order: Vec<String>,
    /// The file's bytes. `None`: the file is absent.
    pub(super) bytes: Option<Vec<u8>>,
}

impl Layout {
    /// An absent table: no rows, and only the key column. A write appends
    /// the columns its cells have, in the schema's order, so it never adds a
    /// column the table it came from lacks.
    pub(super) fn empty() -> Self {
        Self {
            table: Table {
                header: vec![KEY.to_owned()],
                rows: BTreeMap::new(),
                schema_status: SchemaStatus::Current,
            },
            order: Vec::new(),
            bytes: None,
        }
    }
}

fn invalid(why: impl Into<String>) -> TableError {
    TableError::Invalid(why.into())
}

/// Reads `kind`'s table under `root`. `None` when the file is absent.
/// Invalid while the task schema is not current, and when the file does not
/// parse or [`check`] refuses it.
pub(super) fn load(root: &Path, kind: TableKind) -> Result<Option<Layout>, TableError> {
    load_with(root, kind, &schema(root)?)
}

/// The workspace's `tasks/SCHEMA.json`, which must declare the current
/// schema.
pub(super) fn schema(root: &Path) -> Result<String, TableError> {
    let manifest = optional(fs::read_to_string(root.join(TASK_SCHEMA)))?;
    match csv_merge::schema_status(manifest.as_deref()) {
        Ok(SchemaStatus::Current) => Ok(manifest.unwrap_or_default()),
        Ok(SchemaStatus::Legacy) => Err(invalid("the task schema is not current")),
        Err(error) => Err(invalid(format!("{error:#}"))),
    }
}

/// [`load`], with the schema already read.
pub(super) fn load_with(
    root: &Path,
    kind: TableKind,
    manifest: &str,
) -> Result<Option<Layout>, TableError> {
    let Some(bytes) = optional(fs::read(root.join(kind.file())))? else {
        return Ok(None);
    };
    let text = std::str::from_utf8(&bytes).map_err(|_| invalid("the table is not UTF-8"))?;
    let table = csv_merge::parse(text, SchemaStatus::Current)
        .map_err(|error| invalid(error.to_string()))?;
    check(&table, manifest)?;
    let key = table.column(KEY).expect("check found the key column");
    let order = file_order(text, key)?;
    Ok(Some(Layout {
        table,
        order,
        bytes: Some(bytes),
    }))
}

/// What a valid table holds: a `task_uuid` column, every row keyed by a
/// canonical non-nil UUID, column names Brain can write as fields, and what
/// `csv_merge::validate_for_merge` asks of the schema in `manifest`. A read
/// refuses a file that fails it, and a write refuses to write one.
pub(super) fn check(table: &Table, manifest: &str) -> Result<(), TableError> {
    if table.column(KEY).is_none() {
        return Err(invalid("the table has no task_uuid column"));
    }
    csv_merge::validate_for_merge(Some(manifest), &[table])
        .map_err(|error| invalid(format!("{error:#}")))?;
    if let Some(column) = table.header.iter().find(|column| !is_column_name(column)) {
        return Err(invalid(format!(
            "the column name {column:?} is not supported"
        )));
    }
    if let Some(row) = table.rows.keys().find(|row| !is_canonical_uuid(row)) {
        return Err(invalid(format!(
            "the task_uuid {row} is not a canonical, non-nil UUID"
        )));
    }
    Ok(())
}

fn optional<T>(result: io::Result<T>) -> Result<Option<T>, TableError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(TableError::Io(error)),
    }
}

/// A column name a field can carry and a CSV header can hold unquoted.
fn is_column_name(column: &str) -> bool {
    !column.is_empty()
        && column
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn is_canonical_uuid(text: &str) -> bool {
    uuid::Uuid::parse_str(text).is_ok_and(|id| !id.is_nil() && id.to_string() == text)
}

/// The row keys in the order the file holds them.
fn file_order(text: &str, key: usize) -> Result<Vec<String>, TableError> {
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut order = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|error| invalid(error.to_string()))?;
        if let Some(row) = record.get(key) {
            order.push(row.to_owned());
        }
    }
    Ok(order)
}

/// The table's cells: `Row: Present` for each row, and a `Field` with the
/// cell's text for every other column.
pub(super) fn cells(path: &RelPath, table: &Table) -> Cells {
    let mut out = Cells::new();
    for (row, values) in &table.rows {
        out.insert(
            Target::Row {
                table: path.clone(),
                row: row.clone(),
            },
            Value::Present,
        );
        for (column, value) in table.header.iter().zip(values) {
            if column != KEY {
                out.insert(
                    Target::Field {
                        table: path.clone(),
                        row: row.clone(),
                        field: column.clone(),
                    },
                    Value::Text(value.clone()),
                );
            }
        }
    }
    out
}

/// `wanted` laid out on `base`: its columns in their order, then new ones
/// appended in the schema's order; its rows in their order without the ones
/// `wanted` drops, then new ones sorted by `task_uuid`. A missing cell is
/// empty. Returns the table and its row order.
pub(super) fn render(base: &Layout, wanted: &Cells) -> (Table, Vec<String>) {
    let mut rows: BTreeMap<&str, BTreeMap<&str, &str>> = BTreeMap::new();
    for target in wanted.keys() {
        if let Target::Row { row, .. } = target
            && wanted.get(target) == Some(&Value::Present)
        {
            rows.insert(row, BTreeMap::new());
        }
    }
    let mut new_columns = BTreeSet::new();
    for (target, value) in wanted {
        if let (Target::Field { row, field, .. }, Value::Text(text)) = (target, value)
            && field != KEY
            && is_column_name(field)
            && let Some(cells) = rows.get_mut(row.as_str())
        {
            cells.insert(field, text);
            if !base.table.header.contains(field) {
                new_columns.insert(field.clone());
            }
        }
    }
    let mut header = base.table.header.clone();
    header.extend(crate::tasks::schema::canonical_current_header(
        &new_columns.into_iter().collect::<Vec<_>>(),
    ));
    let known: HashSet<&str> = base.order.iter().map(String::as_str).collect();
    let mut order: Vec<String> = base
        .order
        .iter()
        .filter(|row| rows.contains_key(row.as_str()))
        .cloned()
        .collect();
    order.extend(
        rows.keys()
            .filter(|row| !known.contains(*row))
            .map(|row| (*row).to_owned()),
    );
    let rows = rows
        .into_iter()
        .map(|(row, cells)| {
            let values = header
                .iter()
                .map(|column| {
                    if column == KEY {
                        row.to_owned()
                    } else {
                        cells
                            .get(column.as_str())
                            .map_or_else(String::new, |v| (*v).to_owned())
                    }
                })
                .collect();
            (row.to_owned(), values)
        })
        .collect();
    let table = Table {
        header,
        rows,
        schema_status: SchemaStatus::Current,
    };
    (table, order)
}

/// The file's bytes: the header, then the rows in `order`, written with the
/// settings every task writer uses (`tasks::complete`'s `write_csv`).
pub(super) fn serialize(table: &Table, order: &[String]) -> Result<Vec<u8>, TableError> {
    let mut writer = csv::WriterBuilder::new().from_writer(Vec::new());
    let io = |error: csv::Error| TableError::Io(io::Error::other(error));
    writer.write_record(&table.header).map_err(io)?;
    for row in order {
        if let Some(values) = table.rows.get(row) {
            writer.write_record(values).map_err(io)?;
        }
    }
    writer
        .into_inner()
        .map_err(|error| TableError::Io(io::Error::other(error.to_string())))
}
