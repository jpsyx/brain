//! The derived `tasks` list of each project's `.METADATA.json` (plan unit
//! M3.3, step 8), regenerated after a table write.
//!
//! Both tables name projects. While the other table is valid, a list is
//! regenerated from both. While it is absent or invalid its rows are
//! unknown, never empty: a list keeps the IDs of the other table's
//! namespace as they are, and only the written table's IDs follow it. A
//! list that does not change leaves its file untouched, and a list that
//! does replaces only the `tasks` value, keeping every other byte.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::ordered_json::{parse_object, pretty, render_object};
use super::{TableKind, atomic, layout};
use crate::logging::log;
use crate::sync::csv_merge::{Table, project_task_lists};

/// The display IDs each project name has in one table.
type Lists = BTreeMap<String, Vec<String>>;

/// Regenerates every project's list after `written`, `kind`'s table, was
/// written. Failures are logged: the lists are derived local state.
pub(super) fn regenerate(root: &Path, kind: TableKind, written: &Table) {
    let mine = project_task_lists([written]);
    let other = match layout::load(root, kind.sibling()) {
        Ok(Some(file)) => Some(project_task_lists([&file.table])),
        Ok(None) => None,
        Err(error) => {
            log(format!(
                "sync: {} is unreadable, its project task IDs are kept as listed: {error}",
                kind.sibling().file()
            ));
            None
        }
    };
    for path in metadata_paths(root) {
        if let Err(error) = regenerate_one(&path, kind, &mine, other.as_ref()) {
            log(format!(
                "sync: project task list of {} not regenerated: {error}",
                path.display()
            ));
        }
    }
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

fn regenerate_one(
    path: &Path,
    kind: TableKind,
    mine: &Lists,
    other: Option<&Lists>,
) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let mut pairs = parse_object(&bytes).map_err(|error| error.to_string())?;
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
    let mut wanted: BTreeSet<String> = mine.get(&project).into_iter().flatten().cloned().collect();
    match other {
        Some(lists) => wanted.extend(lists.get(&project).into_iter().flatten().cloned()),
        None => wanted.extend(listed.iter().flatten().filter(|id| !kind.owns(id)).cloned()),
    }
    let wanted: Vec<String> = wanted.into_iter().collect();
    let index = pairs.iter().position(|(name, _)| name == "tasks");
    if listed.as_ref() == Some(&wanted) || (index.is_none() && wanted.is_empty()) {
        return Ok(());
    }
    let tasks = pretty(&serde_json::json!(wanted));
    match index {
        Some(index) => pairs[index].1 = tasks,
        None => pairs.push(("tasks".to_owned(), tasks)),
    }
    atomic::replace(path, &render_object(&pairs)).map_err(|error| error.to_string())
}
