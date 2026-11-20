//! The derived `tasks` list of each project's `.METADATA.json` (plan unit
//! M3.3, step 8, and M3.4, step 5), regenerated after a table write and in
//! every project document the metadata adapter writes.
//!
//! Both tables name projects. A list holds what each valid table says. While
//! a table is absent or invalid its rows are unknown, never empty: a list
//! keeps the listed IDs of that table's namespace as they are. A list that
//! does not change leaves its file untouched, and a list that does replaces
//! only the `tasks` value, keeping every other byte.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use brain_sync::RelPath;

use super::ordered_json::{Pairs, parse_object, pretty, render_object};
use super::{TableKind, atomic, layout};
use crate::logging::log;
use crate::sync::csv_merge::{Table, project_task_lists};

/// The display IDs each project name has in one table.
type Lists = BTreeMap<String, Vec<String>>;

/// What each table says about the projects. `None`: the table is absent or
/// invalid, so its rows are unknown.
pub(super) struct Sources([(TableKind, Option<Lists>); 2]);

impl Sources {
    /// Both tables as they are on disk under `root`.
    pub(super) fn load(root: &Path) -> Self {
        Self([TableKind::Tasks, TableKind::Habits].map(|kind| (kind, lists(root, kind))))
    }

    /// `kind`'s table as `written`, and the other as it is on disk.
    fn after_write(root: &Path, kind: TableKind, written: &Table) -> Self {
        let other = kind.sibling();
        Self([
            (kind, Some(project_task_lists([written]))),
            (other, lists(root, other)),
        ])
    }

    /// The list `project` should hold, given what it lists now: every ID a
    /// valid table gives it and, while some table is unknown, each listed ID
    /// no valid table owns. With both tables valid nothing else is kept.
    fn list(&self, project: &str, listed: &[String]) -> Vec<String> {
        let mut wanted = BTreeSet::new();
        for (_, lists) in &self.0 {
            if let Some(ids) = lists.as_ref().and_then(|lists| lists.get(project)) {
                wanted.extend(ids.iter().cloned());
            }
        }
        if self.0.iter().any(|(_, lists)| lists.is_none()) {
            let known = |id: &str| {
                self.0
                    .iter()
                    .any(|(kind, lists)| lists.is_some() && kind.owns(id))
            };
            wanted.extend(listed.iter().filter(|id| !known(id)).cloned());
        }
        wanted.into_iter().collect()
    }
}

/// `kind`'s project lists, or `None` while the table is absent or invalid.
fn lists(root: &Path, kind: TableKind) -> Option<Lists> {
    match layout::load(root, kind) {
        Ok(Some(file)) => Some(project_task_lists([&file.table])),
        Ok(None) => None,
        Err(error) => {
            log(format!(
                "sync: {} is unreadable, its project task IDs are kept as listed: {error}",
                kind.file()
            ));
            None
        }
    }
}

/// Regenerates every project's list after `written`, `kind`'s table, was
/// written. Failures are logged: the lists are derived local state.
pub(super) fn regenerate(root: &Path, kind: TableKind, written: &Table) {
    let sources = Sources::after_write(root, kind, written);
    for path in metadata_paths(root) {
        if let Err(error) = regenerate_one(&path, &sources) {
            log(format!(
                "sync: project task list of {} not regenerated: {error}",
                path.display()
            ));
        }
    }
}

/// True when `path` is a project's document: `projects/<name>/.METADATA.json`
/// or `archive/projects/<name>/.METADATA.json`.
pub(super) fn is_project(path: &RelPath) -> bool {
    let parts: Vec<&str> = path.as_str().split('/').collect();
    matches!(
        parts.as_slice(),
        ["projects", _, ".METADATA.json"] | ["archive", "projects", _, ".METADATA.json"]
    )
}

/// Every `.METADATA.json` of a project under `projects/` or
/// `archive/projects/`, in a stable order.
fn metadata_paths(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for base in ["projects", "archive/projects"] {
        let Ok(entries) = fs::read_dir(root.join(base)) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path().join(".METADATA.json"))
            .filter(|path| path.is_file())
            .collect();
        paths.sort();
        out.extend(paths);
    }
    out
}

fn regenerate_one(path: &Path, sources: &Sources) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let mut pairs = parse_object(&bytes).map_err(|error| error.to_string())?;
    if !update(&mut pairs, path, sources) {
        return Ok(());
    }
    atomic::replace(path, Some(&bytes), &render_object(&pairs)).map_err(|error| error.to_string())
}

/// Sets the `tasks` value of `pairs`, the document at `path`, to the list
/// `sources` give its project. Returns false, leaving `pairs` as they are,
/// when the list is unchanged, or absent and would be empty. A new list is
/// appended after every other key.
pub(super) fn update(pairs: &mut Pairs, path: &Path, sources: &Sources) -> bool {
    let value = |key: &str| pairs.iter().find(|(name, _)| name == key).map(|(_, v)| v);
    let project = value("name")
        .and_then(|name| serde_json::from_str::<String>(name.get()).ok())
        .or_else(|| {
            let dir = path.parent()?.file_name()?.to_str()?;
            Some(dir.to_owned())
        })
        .unwrap_or_default();
    let listed: Option<Vec<String>> =
        value("tasks").and_then(|tasks| serde_json::from_str(tasks.get()).ok());
    let wanted = sources.list(&project, listed.as_deref().unwrap_or_default());
    let index = pairs.iter().position(|(name, _)| name == "tasks");
    if listed.as_ref() == Some(&wanted) || (index.is_none() && wanted.is_empty()) {
        return false;
    }
    let tasks = pretty(&serde_json::json!(wanted));
    match index {
        Some(index) => pairs[index].1 = tasks,
        None => pairs.push(("tasks".to_owned(), tasks)),
    }
    true
}
