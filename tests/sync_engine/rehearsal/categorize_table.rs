//! What differs between two versions of a claimed task table (plan units
//! M6.7a and M6.7d), rows compared by `task_uuid` and cells by column name.
//! A column is named only when Brain's task or habit schema defines it; any
//! other is "other column".

use std::collections::{BTreeMap, BTreeSet};

use super::Label;
use crate::support::{HABITS_HEADER, TASKS_HEADER};

const KEY_COLUMN: &str = "task_uuid";
const OTHER_COLUMN: &str = "other column";

/// The name a report may print for a column: one of the task or habit
/// schema's own, borrowed from those fixed headers, or "other column".
fn column_label(column: &str) -> &'static str {
    TASKS_HEADER
        .trim_end()
        .split(',')
        .chain(HABITS_HEADER.trim_end().split(','))
        .find(|known| *known == column)
        .unwrap_or(OTHER_COLUMN)
}

/// How many common rows hold other cells, in fixed buckets.
pub(super) fn rows_bucket(rows: usize) -> &'static str {
    match rows {
        0 => "none",
        1 => "1",
        2..10 => "2 to 9",
        10..100 => "10 to 99",
        _ => "100 or more",
    }
}

/// What differs between two task tables, keyed by `task_uuid`.
pub(super) fn tables(left: &[u8], right: &[u8]) -> Vec<Label> {
    let (Some(a), Some(c)) = (records(left), records(right)) else {
        return vec![("table", "does not parse on A or C")];
    };
    let mut out = Vec::new();
    if a.header != c.header {
        let same: BTreeSet<_> = a.header.iter().collect();
        out.push(if same == c.header.iter().collect() {
            ("table", "same columns in another order")
        } else {
            ("table", "columns differ")
        });
    }
    let (rows_a, rows_c) = (a.rows(), c.rows());
    if rows_a.keys().any(|key| !rows_c.contains_key(key)) {
        out.push(("table", "rows only on A"));
    }
    if rows_c.keys().any(|key| !rows_a.contains_key(key)) {
        out.push(("table", "rows only on C"));
    }
    let changed = cells_that_differ(&rows_a, &rows_c);
    if !changed.rows.is_empty() {
        out.push(("table", "a row's cells differ"));
        out.push(("rows whose cells differ", rows_bucket(changed.rows.len())));
        out.extend(
            changed
                .columns
                .iter()
                .map(|column| ("column differs", column_label(column))),
        );
    }
    let common = |of: &Records, other: &BTreeMap<String, BTreeMap<String, String>>| {
        of.keys()
            .into_iter()
            .filter(|key| other.contains_key(key))
            .collect::<Vec<_>>()
    };
    if common(&a, &rows_c) != common(&c, &rows_a) {
        out.push(("table", "row order differs"));
    }
    if out.is_empty() {
        out.push(("table", "quoting or line endings differ"));
    }
    out
}

/// The rows both tables hold whose cells differ, and the columns they
/// differ in. A column only one side has differs wherever the other side's
/// cell is not there.
struct Changed<'a> {
    rows: BTreeSet<&'a str>,
    columns: BTreeSet<&'a str>,
}

fn cells_that_differ<'a>(
    left: &'a BTreeMap<String, BTreeMap<String, String>>,
    right: &'a BTreeMap<String, BTreeMap<String, String>>,
) -> Changed<'a> {
    let mut changed = Changed {
        rows: BTreeSet::new(),
        columns: BTreeSet::new(),
    };
    for (key, row) in left {
        let Some(other) = right.get(key) else {
            continue;
        };
        for column in row.keys().chain(other.keys()) {
            if row.get(column) != other.get(column) {
                changed.rows.insert(key);
                changed.columns.insert(column);
            }
        }
    }
    changed
}

/// A CSV's header and records.
struct Records {
    header: Vec<String>,
    body: Vec<Vec<String>>,
}

impl Records {
    fn key(&self) -> Option<usize> {
        self.header.iter().position(|column| column == KEY_COLUMN)
    }

    /// The row keys in file order.
    fn keys(&self) -> Vec<String> {
        self.key().map_or_else(Vec::new, |at| {
            self.body
                .iter()
                .filter_map(|record| record.get(at).cloned())
                .collect()
        })
    }

    /// Each row by key, its cells by column name.
    fn rows(&self) -> BTreeMap<String, BTreeMap<String, String>> {
        let Some(at) = self.key() else {
            return BTreeMap::new();
        };
        self.body
            .iter()
            .filter_map(|record| {
                let cells = self.header.iter().cloned().zip(record.iter().cloned());
                Some((record.get(at)?.clone(), cells.collect()))
            })
            .collect()
    }
}

fn records(bytes: &[u8]) -> Option<Records> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(bytes);
    let mut all = reader
        .records()
        .map(|record| record.map(|record| record.iter().map(str::to_owned).collect()))
        .collect::<Result<Vec<Vec<String>>, _>>()
        .ok()?
        .into_iter();
    Some(Records {
        header: all.next().unwrap_or_default(),
        body: all.collect(),
    })
}
