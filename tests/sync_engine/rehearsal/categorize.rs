//! Where two trees differ, as categories that name nothing in the
//! workspace (plan units M6.7a and M6.7d). Every label is a `&'static str`
//! of the test, so no path, file name, extension, key, column, value or
//! content read from the workspace can reach the output. A `.METADATA.json`
//! key, a table's column and a file's path are named only when Brain's own
//! schemas or writers define them (`categorize_json`, `categorize_table`,
//! `categorize_file`).

#[path = "categorize_file.rs"]
mod file;
#[path = "categorize_json.rs"]
mod json;
#[path = "categorize_table.rs"]
mod table;

use std::collections::{BTreeMap, BTreeSet};

use super::content::{METADATA, TABLES};

/// The extension classes counted by name; any other, or none, is "other".
const EXTENSIONS: [&str; 3] = ["md", "json", "csv"];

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

    /// Counts one file under `label` of `facet`.
    pub fn count(&mut self, facet: &'static str, label: &'static str) {
        *self.0.entry((facet, label)).or_insert(0) += 1;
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
    if kind == "other file" {
        out.insert(("Brain-managed name", file::managed(path)));
    }
    let (Some(left), Some(right)) = (left, right) else {
        return out;
    };
    out.insert(("size on C", size_change(left.len(), right.len())));
    if extension == "json" {
        out.extend(json::json(left, right));
    } else if table {
        out.extend(table::tables(left, right));
    } else {
        out.insert(("content", file::text(left, right)));
    }
    if kind == "other file" {
        out.extend(file::file(left, right));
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

#[cfg(test)]
#[path = "categorize_tests.rs"]
mod tests;
