//! The adapter of `.METADATA.json` documents (plan unit M3.4, design 4.2,
//! clarifications C2 and C3).
//!
//! Each top-level key except `tasks` is one `Meta` cell whose text is the
//! value's canonical JSON. `tasks` is never a cell: each Mac regenerates a
//! project's list from its own task tables. A write runs under the
//! task-store lock, keeps the file's key order and every value it does not
//! change byte for byte, and replaces the file atomically.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use brain_sync::model::canonical_bytes;
use brain_sync::table::{Cells, TableAdapter, TableError, TableHistory};
use brain_sync::{RelPath, Target, Value};
use serde_json::value::RawValue;

use super::ordered_json::{Pairs, parse_object, pretty, render_object};
use super::{atomic, owner, projects};
use crate::tasks::store_lock::BOUNDED_TIMEOUT;
use crate::workspace::WorkspaceContext;

/// The file name the adapter claims, wherever it is.
const FILE_NAME: &str = ".METADATA.json";
/// The derived key, never a cell.
const TASKS: &str = "tasks";

/// The adapter of every `.METADATA.json`.
#[derive(Debug)]
pub struct MetadataTable {
    workspace: WorkspaceContext,
    lock_timeout: Duration,
}

impl MetadataTable {
    #[must_use]
    pub fn new(workspace: &WorkspaceContext) -> Self {
        Self {
            workspace: workspace.clone(),
            lock_timeout: BOUNDED_TIMEOUT,
        }
    }

    /// Waits at most `timeout` for the task-store lock.
    #[cfg(test)]
    pub(super) const fn with_lock_timeout(mut self, timeout: Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }
}

impl TableAdapter for MetadataTable {
    fn claims(&self, path: &RelPath) -> bool {
        path.as_str().rsplit('/').next() == Some(FILE_NAME)
    }

    fn read(&self, root: &Path, path: &RelPath) -> Result<Option<Cells>, TableError> {
        debug_assert!(self.claims(path));
        Ok(load(root, path)?.map(|document| document.cells))
    }

    /// Plan unit M3.4, steps 1 to 5. Nothing desired removes the file
    /// unless it holds a `tasks` list that is not empty, which is kept alone.
    fn write(
        &self,
        root: &Path,
        path: &RelPath,
        _history: &dyn TableHistory,
        decide: &mut dyn FnMut(&Cells) -> Result<Cells, TableError>,
    ) -> Result<Cells, TableError> {
        debug_assert!(self.claims(path));
        let _owner = owner::own(&self.workspace, self.lock_timeout)?;
        let file = path.under(root);
        let base = load(root, path)?.unwrap_or_default();
        let wanted = decide(&base.cells)?;
        if wanted == base.cells {
            return Ok(base.cells);
        }
        let desired = desired(path, &wanted);
        if desired.is_empty() && !has_task_list(&base.pairs) {
            atomic::remove(&file).map_err(TableError::Io)?;
            return Ok(Cells::new());
        }
        let mut pairs = render(&base, path, &desired)?;
        if projects::is_project(path) {
            projects::update(&mut pairs, &file, &projects::Sources::load(root));
        }
        let bytes = render_object(&pairs);
        // Values from another Mac must make a file `read` accepts.
        let written = cells(
            path,
            &parse_object(&bytes).map_err(|error| not_an_object(&error))?,
        )?;
        if base.bytes.as_deref() != Some(bytes.as_slice()) {
            atomic::replace(&file, &bytes).map_err(TableError::Io)?;
        }
        Ok(written)
    }
}

/// One document as read: its pairs in file order, its cells and its bytes.
/// The default is an absent document.
#[derive(Default)]
struct Document {
    pairs: Pairs,
    cells: Cells,
    bytes: Option<Vec<u8>>,
}

/// The document at `path`. `None` when the file is absent; `Invalid` when it
/// is not one JSON object with distinct keys, or a value has no canonical
/// JSON.
fn load(root: &Path, path: &RelPath) -> Result<Option<Document>, TableError> {
    let bytes = match fs::read(path.under(root)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(TableError::Io(error)),
    };
    let pairs = parse_object(&bytes).map_err(|error| not_an_object(&error))?;
    let cells = cells(path, &pairs)?;
    Ok(Some(Document {
        pairs,
        cells,
        bytes: Some(bytes),
    }))
}

fn not_an_object(error: &serde_json::Error) -> TableError {
    TableError::Invalid(format!(
        "the document is not one JSON object with distinct keys: {error}"
    ))
}

fn meta(path: &RelPath, key: &str) -> Target {
    Target::Meta {
        path: path.clone(),
        key: key.to_owned(),
    }
}

/// One `Meta` cell per key except `tasks`, holding the value's canonical
/// JSON.
fn cells(path: &RelPath, pairs: &Pairs) -> Result<Cells, TableError> {
    let mut out = Cells::new();
    for (key, raw) in pairs {
        if key != TASKS {
            out.insert(meta(path, key), Value::Text(canonical(key, raw)?));
        }
    }
    Ok(out)
}

/// The canonical JSON of `raw`. A float, or an integer past 64 bits, has
/// none (contract 5.1).
fn canonical(key: &str, raw: &RawValue) -> Result<String, TableError> {
    let value: serde_json::Value =
        serde_json::from_str(raw.get()).map_err(|error| not_an_object(&error))?;
    canonical_bytes(&value)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(|| {
            TableError::Invalid(format!(
                "the value of {key:?} holds a fractional or out-of-range number, \
                 which sync cannot carry"
            ))
        })
}

/// The `Text` value of each of this document's `Meta` keys in `wanted`,
/// except `tasks`, which is derived.
fn desired<'a>(path: &RelPath, wanted: &'a Cells) -> BTreeMap<&'a str, &'a str> {
    wanted
        .iter()
        .filter_map(|(target, value)| match (target, value) {
            (Target::Meta { path: of, key }, Value::Text(text)) if of == path && key != TASKS => {
                Some((key.as_str(), text.as_str()))
            }
            _ => None,
        })
        .collect()
}

/// True when `pairs` hold a `tasks` value that is not an empty list.
fn has_task_list(pairs: &Pairs) -> bool {
    pairs.iter().any(|(key, raw)| {
        key == TASKS
            && serde_json::from_str::<serde_json::Value>(raw.get())
                .map_or(true, |value| value != serde_json::json!([]))
    })
}

/// `desired` laid out on `base`: its keys in their order, each unchanged
/// value byte for byte, undesired keys dropped and `tasks` kept as it is,
/// then new keys appended sorted.
fn render(
    base: &Document,
    path: &RelPath,
    desired: &BTreeMap<&str, &str>,
) -> Result<Pairs, TableError> {
    let mut out = Pairs::new();
    for (key, raw) in &base.pairs {
        if key == TASKS {
            out.push((key.clone(), raw.clone()));
        } else if let Some(text) = desired.get(key.as_str()) {
            let unchanged =
                base.cells.get(&meta(path, key)) == Some(&Value::Text((*text).to_owned()));
            let value = if unchanged {
                raw.clone()
            } else {
                value(key, text)?
            };
            out.push((key.clone(), value));
        }
    }
    for (key, text) in desired {
        if !base.pairs.iter().any(|(seen, _)| seen == key) {
            out.push(((*key).to_owned(), value(key, text)?));
        }
    }
    Ok(out)
}

/// The pretty value of a cell's text, which must be canonical JSON: every
/// cell `read` makes is, so any other text did not come from a document.
fn value(key: &str, text: &str) -> Result<Box<RawValue>, TableError> {
    let parsed: serde_json::Value = serde_json::from_str(text).map_err(|error| {
        TableError::Invalid(format!("the value of {key:?} is not JSON: {error}"))
    })?;
    if canonical_bytes(&parsed).ok().as_deref() != Some(text.as_bytes()) {
        return Err(TableError::Invalid(format!(
            "the value of {key:?} is not canonical JSON"
        )));
    }
    Ok(pretty(&parsed))
}
