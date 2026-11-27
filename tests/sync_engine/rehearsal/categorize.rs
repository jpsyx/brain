//! Where two trees differ, as categories that name nothing in the
//! workspace (plan unit M6.7a). Every label is a `&'static str` from this
//! file, so no path, file name, extension, key or value read from the
//! workspace can reach the output. A `.METADATA.json` key is named only
//! when Brain's own schemas define it; any other is "other key".

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::Value;

/// Top-level `.METADATA.json` keys Brain's schemas define: a project's
/// (`project::model::Metadata`, the backlog purge's breadcrumb) and a
/// resource's (`reindex::resources`).
const KEYS: [&str; 17] = [
    "name",
    "namespace",
    "title",
    "status",
    "priority",
    "due",
    "directory",
    "tasks",
    "deleted_backlog_tasks",
    "zotero_key",
    "authors",
    "year",
    "item_type",
    "type",
    "collection",
    "tags",
    "attachments",
];
const OTHER_KEY: &str = "other key";

/// The extension classes counted by name; any other, or none, is "other".
const EXTENSIONS: [&str; 3] = ["md", "json", "csv"];

/// The task tables the table adapter claims.
const TABLES: [&str; 2] = ["tasks/tasks.csv", "tasks/habits.csv"];
const METADATA: &str = ".METADATA.json";
const KEY_COLUMN: &str = "task_uuid";

/// One category: a facet and a label within it.
type Label = (&'static str, &'static str);

/// How many files fall in each category. A file counts once per label.
#[derive(Default)]
pub struct Tally(BTreeMap<Label, u64>);

impl Tally {
    /// Adds the file at `path` as `left` (Mac A) and `right` (Mac C) hold
    /// it; `None` where a side lacks it.
    pub fn add(&mut self, path: &str, left: Option<&[u8]>, right: Option<&[u8]>) {
        for label in classify(path, left, right) {
            *self.0.entry(label).or_insert(0) += 1;
        }
    }

    /// One line per facet: `<group> by <facet>: <label> <count>, ...`.
    pub fn lines(&self, group: &str) -> Vec<String> {
        let mut facets: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for ((facet, label), count) in &self.0 {
            facets
                .entry(facet)
                .or_default()
                .push(format!("{label} {count}"));
        }
        facets
            .into_iter()
            .map(|(facet, counts)| format!("{group} by {facet}: {}", counts.join(", ")))
            .collect()
    }
}

/// The categories of one file. Both sides present: also its size change
/// and what differs in it.
pub fn classify(path: &str, left: Option<&[u8]>, right: Option<&[u8]>) -> BTreeSet<Label> {
    let name = path.rsplit('/').next().unwrap_or_default();
    let table = TABLES.contains(&path);
    let kind = if name == METADATA {
        "metadata document"
    } else if table {
        "claimed table"
    } else {
        "other file"
    };
    let extension = extension_class(name);
    let mut out = BTreeSet::from([("kind", kind), ("extension", extension)]);
    let (Some(left), Some(right)) = (left, right) else {
        return out;
    };
    out.insert(("size on C", size_change(left.len(), right.len())));
    if extension == "json" {
        out.extend(json(left, right));
    } else if table {
        out.extend(tables(left, right));
    } else {
        out.insert(("content", text(left, right)));
    }
    out
}

/// The class of a file name's extension, from [`EXTENSIONS`].
fn extension_class(name: &str) -> &'static str {
    // A leading dot starts a hidden name, not an extension.
    let extension = match name.rfind('.') {
        Some(at) if at > 0 => &name[at + 1..],
        _ => "",
    };
    EXTENSIONS
        .iter()
        .find(|known| known.eq_ignore_ascii_case(extension))
        .copied()
        .unwrap_or("other")
}

/// How C's size compares with A's.
pub fn size_change(left: usize, right: usize) -> &'static str {
    const KIB: usize = 1024;
    let delta = left.abs_diff(right);
    let larger = right > left;
    match delta {
        0 => "equal",
        _ if delta < KIB => {
            ["smaller by under 1 KiB", "larger by under 1 KiB"][usize::from(larger)]
        }
        _ if delta < 64 * KIB => {
            ["smaller by under 64 KiB", "larger by under 64 KiB"][usize::from(larger)]
        }
        _ => ["smaller by 64 KiB or more", "larger by 64 KiB or more"][usize::from(larger)],
    }
}

/// The name a report may print for a top-level key.
fn key_label(key: &str) -> &'static str {
    KEYS.iter()
        .find(|known| **known == key)
        .copied()
        .unwrap_or(OTHER_KEY)
}

/// What differs between two JSON documents: keys only on one side, values
/// that differ, and the layout.
fn json(left: &[u8], right: &[u8]) -> Vec<Label> {
    let (Some(a), Some(c)) = (object(left), object(right)) else {
        return vec![("json", "not one object on A or C")];
    };
    let mut out = Vec::new();
    for (key, value) in &a {
        match c.iter().find(|(other, _)| other == key) {
            None => out.push(("key only on A", key_label(key))),
            Some((_, other)) if other != value => out.push(("value differs", key_label(key))),
            Some(_) => {}
        }
    }
    for (key, _) in &c {
        if !a.iter().any(|(other, _)| other == key) {
            out.push(("key only on C", key_label(key)));
        }
    }
    let order = |of: &[(String, Value)], among: &[(String, Value)]| -> Vec<String> {
        of.iter()
            .filter(|(key, _)| among.iter().any(|(other, _)| other == key))
            .map(|(key, _)| key.clone())
            .collect()
    };
    let mut layout = Vec::new();
    if order(&a, &c) != order(&c, &a) {
        layout.push(("layout", "key order differs"));
    }
    if indentation(left) != indentation(right) {
        layout.push(("layout", "indentation differs"));
    }
    if left.ends_with(b"\n") != right.ends_with(b"\n") {
        layout.push(("layout", "trailing newline differs"));
    }
    if layout.is_empty() && out.is_empty() {
        layout.push(("layout", "other spacing or escapes differ"));
    }
    out.extend(layout);
    out
}

/// The leading whitespace of the first indented line.
fn indentation(bytes: &[u8]) -> &[u8] {
    bytes
        .split(|byte| *byte == b'\n')
        .map(|line| {
            let end = line
                .iter()
                .position(|byte| *byte != b' ' && *byte != b'\t')
                .unwrap_or(line.len());
            &line[..end]
        })
        .find(|lead| !lead.is_empty())
        .unwrap_or_default()
}

/// What differs between two task tables, keyed by `task_uuid`.
fn tables(left: &[u8], right: &[u8]) -> Vec<Label> {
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
    if rows_a
        .iter()
        .any(|(key, row)| rows_c.get(key).is_some_and(|other| other != row))
    {
        out.push(("table", "a row's cells differ"));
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

/// Whether two other files differ only in whitespace.
fn text(left: &[u8], right: &[u8]) -> &'static str {
    let squeeze = |bytes: &[u8]| -> Vec<u8> {
        bytes
            .iter()
            .copied()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect()
    };
    if squeeze(left) == squeeze(right) {
        "differs only in whitespace"
    } else {
        "differs"
    }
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

/// A JSON object's top-level pairs in file order.
fn object(bytes: &[u8]) -> Option<Vec<(String, Value)>> {
    serde_json::from_slice::<Ordered>(bytes)
        .ok()
        .map(|ordered| ordered.0)
}

struct Ordered(Vec<(String, Value)>);

impl<'de> serde::Deserialize<'de> for Ordered {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(OrderedVisitor)
    }
}

struct OrderedVisitor;

impl<'de> Visitor<'de> for OrderedVisitor {
    type Value = Ordered;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Ordered, A::Error> {
        let mut pairs = Vec::new();
        while let Some(pair) = map.next_entry::<String, Value>()? {
            pairs.push(pair);
        }
        Ok(Ordered(pairs))
    }
}

#[cfg(test)]
#[path = "categorize_tests.rs"]
mod tests;
