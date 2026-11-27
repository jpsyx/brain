//! The derived `tasks` list of each project's `.METADATA.json` (plan unit
//! M3.3, step 8, M3.4, step 5, and M6.7b), regenerated after a table
//! write, in every project document the metadata adapter writes, and when
//! the runner starts.
//!
//! Both tables name projects. A list holds what each valid table says. While
//! a table is absent or invalid its rows are unknown, never empty: a list
//! keeps the listed IDs of that table's namespace as they are. A list that
//! does not change leaves its file untouched, and a list that does replaces
//! only the `tasks` value, keeping every other value and the key order. A
//! `tasks` value that is not a list of IDs is left as it is. A regenerated
//! list is no edit: the file keeps its modification time.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use brain_sync::RelPath;
use brain_sync::table::TableError;

use super::ordered_json::{Pairs, parse_object, pretty, render_object};
use super::{TableKind, atomic, layout, owner};
use crate::logging::log;
use crate::sync::csv_merge::{Table, project_task_lists};
use crate::workspace::WorkspaceContext;

/// A project document's file name, letter for letter.
const DOCUMENT: &str = ".METADATA.json";
/// The derived key.
const TASKS: &str = "tasks";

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
    regenerate_all(root, &Sources::after_write(root, kind, written));
}

/// Plan unit M6.7b: regenerates every project's list from both tables as
/// they are on disk, under the task-store lock, waiting at most `timeout`
/// for it. The runner does this when it starts, as the legacy sync did on
/// each sync: a Mac that installs a project's document derives its list, so
/// a list left stale or missing here must not stay. Returns how many
/// documents were written; only those whose list differs are.
pub(super) fn regenerate_from_disk(
    workspace: &WorkspaceContext,
    timeout: Duration,
) -> Result<usize, TableError> {
    let _owner = owner::own(workspace, timeout)?;
    let root = workspace.root();
    Ok(regenerate_all(root, &Sources::load(root)))
}

/// Regenerates the list of every project document under `root` from
/// `sources`, logging each failure. Returns how many documents were
/// written.
fn regenerate_all(root: &Path, sources: &Sources) -> usize {
    let mut written = 0;
    for path in metadata_paths(root) {
        match regenerate_one(&path, sources) {
            Ok(true) => written += 1,
            Ok(false) => {}
            Err(error) => log(format!(
                "sync: project task list of {} not regenerated: {error}",
                path.display()
            )),
        }
    }
    written
}

/// True when `path` is a project's document: `projects/<name>/.METADATA.json`
/// or `archive/projects/<name>/.METADATA.json`, letter for letter.
pub(super) fn is_project(path: &RelPath) -> bool {
    let parts: Vec<&str> = path.as_str().split('/').collect();
    matches!(
        parts.as_slice(),
        ["projects", _, DOCUMENT] | ["archive", "projects", _, DOCUMENT]
    )
}

/// Every project document under `projects/` or `archive/projects/`, in a
/// stable order. Each name is matched with the directory's own entries,
/// letter for letter, as `is_project` compares a path: on a disk that
/// ignores case, `projects/` also opens `Projects/`, whose documents own
/// their `tasks` key. A link on the way, to a directory or to the
/// document, is never followed: the engine never writes through one either.
fn metadata_paths(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for base in [&["projects"][..], &["archive", "projects"]] {
        let found = base.iter().try_fold(root.to_path_buf(), |dir, name| {
            entry(&dir, name, fs::FileType::is_dir)
        });
        let Some(Ok(entries)) = found.map(fs::read_dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .filter(|project| project.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|project| entry(&project.path(), DOCUMENT, fs::FileType::is_file))
            .collect();
        paths.sort();
        out.extend(paths);
    }
    out
}

/// The entry of `dir` named exactly `name`, when it is not a link and
/// `kind` holds for it.
fn entry(dir: &Path, name: &str, kind: fn(&fs::FileType) -> bool) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .find(|entry| entry.file_name() == name)
        .filter(|entry| entry.file_type().is_ok_and(|found| kind(&found)))
        .map(|entry| entry.path())
}

/// Regenerates the list of the document at `path`. True when it was
/// written: only a list that differs is. The file keeps its modification
/// time, since a regenerated list is no edit of the document and the
/// engine dates a key edit it captures there by that time.
fn regenerate_one(path: &Path, sources: &Sources) -> Result<bool, String> {
    let (bytes, modified) = read_dated(path).map_err(|error| error.to_string())?;
    let mut pairs = parse_object(&bytes).map_err(|error| error.to_string())?;
    if !update(&mut pairs, path, sources)? {
        return Ok(false);
    }
    atomic::replace_dated(path, Some(&bytes), &render_object(&pairs), modified)
        .map(|()| true)
        .map_err(|error| error.to_string())
}

/// The bytes of the file at `path` and their modification time, read as
/// one version: a file that changed while it was read is an error, and the
/// next start or table write tries again.
fn read_dated(path: &Path) -> io::Result<(Vec<u8>, SystemTime)> {
    let before = fs::symlink_metadata(path)?;
    let bytes = fs::read(path)?;
    let after = fs::symlink_metadata(path)?;
    let modified = after.modified()?;
    let steady = before.ino() == after.ino()
        && before.modified()? == modified
        && u64::try_from(bytes.len()).ok() == Some(after.len());
    if steady {
        Ok((bytes, modified))
    } else {
        Err(io::Error::other("the document changed while it was read"))
    }
}

/// Sets the `tasks` value of `pairs`, the document at `path`, to the list
/// `sources` give its project. Returns false, leaving `pairs` as they are,
/// when the list is unchanged. A missing list is added, empty or not,
/// after every other key: Brain's own writers always give a project one
/// (plan unit M6.7b).
///
/// # Errors
///
/// When the value is not a list of IDs, leaving `pairs` as they are: no
/// Brain writer made it, and a list rebuilt without its IDs would drop
/// those of a table that is unknown.
pub(super) fn update(pairs: &mut Pairs, path: &Path, sources: &Sources) -> Result<bool, String> {
    let value = |key: &str| pairs.iter().find(|(name, _)| name == key).map(|(_, v)| v);
    let project = value("name")
        .and_then(|name| serde_json::from_str::<String>(name.get()).ok())
        .or_else(|| {
            let dir = path.parent()?.file_name()?.to_str()?;
            Some(dir.to_owned())
        })
        .unwrap_or_default();
    let listed: Option<Vec<String>> = value(TASKS)
        .map(|tasks| serde_json::from_str(tasks.get()))
        .transpose()
        .map_err(|_| "its `tasks` value is not a list of task IDs, so it is kept".to_owned())?;
    let wanted = sources.list(&project, listed.as_deref().unwrap_or_default());
    if listed.as_ref() == Some(&wanted) {
        return Ok(false);
    }
    let index = pairs.iter().position(|(name, _)| name == TASKS);
    let tasks = pretty(&serde_json::json!(wanted));
    match index {
        Some(index) => pairs[index].1 = tasks,
        None => pairs.push((TASKS.to_owned(), tasks)),
    }
    Ok(true)
}
