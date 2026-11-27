//! The adapter of `.METADATA.json` documents (plan units M3.4 and M6.7b,
//! design 4.2, clarifications C2 and C3).
//!
//! Each top-level key is one `Meta` cell whose text is the value's
//! canonical JSON, except a project document's `tasks`, which is never a
//! cell: each Mac regenerates a project's list from its own task tables.
//! Any other document's `tasks` is a key like the others. A write runs
//! under the task-store lock, keeps the file's key order and every value it
//! does not change byte for byte, and replaces the file atomically.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use brain_sync::model::canonical_bytes;
use brain_sync::table::{Cells, TableAdapter, TableError, TableHistory};
use brain_sync::{RelPath, Target, Value};
use serde_json::value::RawValue;

use super::ordered_json::{Pairs, distinct_keys, parse_object, pretty, render_object};
use super::{atomic, owner, projects};
use crate::logging::log;
use crate::tasks::store_lock::BOUNDED_TIMEOUT;
use crate::workspace::WorkspaceContext;

/// The file name the adapter claims, wherever it is.
const FILE_NAME: &str = ".METADATA.json";
/// The key a project document derives, never a cell there.
const TASKS: &str = "tasks";

/// True when `key` of the document at `path` is derived: a project's
/// `tasks` list.
fn derived(path: &RelPath, key: &str) -> bool {
    key == TASKS && projects::is_project(path)
}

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

    /// Plan unit M3.4, steps 1 to 5.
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
        // Clarification C2: a document exists only while a key has a `Text`
        // winner; a project's `tasks` is derived, never one.
        if desired.is_empty() {
            atomic::remove(&file, base.bytes.as_deref())?;
            return Ok(Cells::new());
        }
        let mut pairs = render(&base, path, &desired)?;
        if projects::is_project(path)
            && let Err(why) = projects::update(&mut pairs, &file, &projects::Sources::load(root))
        {
            log(format!(
                "sync: the task list of {path} is not regenerated: {why}"
            ));
        }
        let bytes = render_object(&pairs);
        // Values from another Mac must make a file `read` accepts.
        let written = cells(
            path,
            &parse_object(&bytes).map_err(|error| not_an_object(&error))?,
        )?;
        if base.bytes.as_deref() != Some(bytes.as_slice()) {
            atomic::replace(&file, base.bytes.as_deref(), &bytes)?;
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

/// One `Meta` cell per key except a project's `tasks`, holding the value's
/// canonical JSON.
fn cells(path: &RelPath, pairs: &Pairs) -> Result<Cells, TableError> {
    let mut out = Cells::new();
    for (key, raw) in pairs {
        if !derived(path, key) {
            out.insert(meta(path, key), Value::Text(canonical(key, raw)?));
        }
    }
    Ok(out)
}

/// The cell text of `raw`: its canonical JSON, or, for a value canonical
/// JSON cannot hold (a fractional number, an integer past 64 bits, contract
/// 5.1), its own bytes, so nothing is rounded. Keys must not repeat at any
/// depth, since a repeated key would be dropped without a word.
fn canonical(key: &str, raw: &RawValue) -> Result<String, TableError> {
    if !distinct_keys(raw.get()) {
        return Err(TableError::Invalid(format!(
            "the value of {key:?} repeats a key"
        )));
    }
    let value: serde_json::Value =
        serde_json::from_str(raw.get()).map_err(|error| not_an_object(&error))?;
    Ok(canonical_bytes(&value)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_else(|| raw.get().to_owned()))
}

/// The `Text` value of each of this document's `Meta` keys in `wanted`,
/// except a project's `tasks`, which is derived.
fn desired<'a>(path: &RelPath, wanted: &'a Cells) -> BTreeMap<&'a str, &'a str> {
    wanted
        .iter()
        .filter_map(|(target, value)| match (target, value) {
            (Target::Meta { path: of, key }, Value::Text(text))
                if of == path && !derived(path, key) =>
            {
                Some((key.as_str(), text.as_str()))
            }
            _ => None,
        })
        .collect()
}

/// `desired` laid out on `base`: its keys in their order, each unchanged
/// value byte for byte, undesired keys dropped and a project's `tasks` kept
/// as it is, then new keys appended sorted.
fn render(
    base: &Document,
    path: &RelPath,
    desired: &BTreeMap<&str, &str>,
) -> Result<Pairs, TableError> {
    let mut out = Pairs::new();
    for (key, raw) in &base.pairs {
        if derived(path, key) {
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

/// The value of a cell's text, which must be what `read` makes: canonical
/// JSON, written pretty, or a value canonical JSON cannot hold with distinct
/// keys at every depth, written as its own bytes. Such a value is never
/// parsed into a `serde_json::Value` to be written, which would round it.
fn value(key: &str, text: &str) -> Result<Box<RawValue>, TableError> {
    let invalid = |why: &str| TableError::Invalid(format!("the value of {key:?} {why}"));
    let parsed: serde_json::Value =
        serde_json::from_str(text).map_err(|_| invalid("is not JSON"))?;
    match canonical_bytes(&parsed) {
        Ok(bytes) if bytes == text.as_bytes() => Ok(pretty(&parsed)),
        Ok(_) => Err(invalid("is not canonical JSON")),
        Err(_) if distinct_keys(text) => {
            RawValue::from_string(text.to_owned()).map_err(|_| invalid("is not JSON"))
        }
        Err(_) => Err(invalid("repeats a key")),
    }
}
