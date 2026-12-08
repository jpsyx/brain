//! The tables a join merges against (plan unit M6.3, milestone review).
//!
//! The legacy engine merged `tasks.csv` and `habits.csv` three ways against
//! a machine-local baseline: the version of each that both Macs last
//! agreed on (`<workspace-cache>/sync/baselines/`). On a first contact with
//! a store, Brain stages those baselines as a directory laid out like the
//! workspace root, `<sync-v2>/join-base/`, with the root's task schema
//! beside them, and the engine reads them with the same table adapters
//! (`EngineConfig::join_base`). Only the cells this Mac changed since the
//! base are then its edits, so a cell it merely still holds never reverts
//! the other Mac's newer edit. With no baseline every differing cell is an
//! edit and the table written last wins it.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};

use crate::sync::csv_sync::TASK_SCHEMA;

/// The staged base's directory in the engine's state directory.
pub const DIR: &str = "join-base";

/// The legacy baselines by file name, and where each table lives.
const TABLES: [(&str, &str); 2] = [
    ("tasks.csv", "tasks/tasks.csv"),
    ("habits.csv", "tasks/habits.csv"),
];

/// Stages the legacy baselines in `baselines` for a join, replacing an
/// earlier staging. `None` when the legacy engine left no baseline.
///
/// # Errors
///
/// When a file cannot be copied.
pub fn stage(root: &Path, baselines: &Path, state_dir: &Path) -> Result<Option<PathBuf>> {
    let dir = state_dir.join(DIR);
    if dir.exists() {
        fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    let present: Vec<(PathBuf, &str)> = TABLES
        .iter()
        .map(|(name, path)| (baselines.join(name), *path))
        .filter(|(from, _)| from.is_file())
        .collect();
    if present.is_empty() {
        return Ok(None);
    }
    let schema = root.join(TASK_SCHEMA);
    let copies = present
        .iter()
        .map(|(from, path)| (from.clone(), *path))
        .chain(schema.is_file().then_some((schema, TASK_SCHEMA)));
    for (from, path) in copies {
        let to = dir.join(path);
        fs::create_dir_all(to.parent().unwrap_or(&dir))
            .and_then(|()| fs::copy(&from, &to))
            .with_context(|| format!("staging {} as {}", from.display(), to.display()))?;
    }
    Ok(Some(dir))
}

/// The base an unfinished join staged at its first contact, if any.
#[must_use]
pub fn staged(state_dir: &Path) -> Option<PathBuf> {
    let dir = state_dir.join(DIR);
    dir.is_dir().then_some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_baselines_are_laid_out_like_the_root_with_the_schema() {
        let (root, cache, state) = (
            tempfile::tempdir().expect("a root"),
            tempfile::tempdir().expect("a baseline directory"),
            tempfile::tempdir().expect("a state directory"),
        );
        fs::create_dir_all(root.path().join("tasks")).expect("the task store");
        fs::write(root.path().join(TASK_SCHEMA), "{}").expect("the schema");
        fs::write(cache.path().join("tasks.csv"), "base\n").expect("a baseline");

        let dir = stage(root.path(), cache.path(), state.path())
            .expect("staged")
            .expect("a base");

        assert_eq!(
            fs::read(dir.join("tasks/tasks.csv")).expect("tasks"),
            b"base\n"
        );
        assert_eq!(fs::read(dir.join(TASK_SCHEMA)).expect("the schema"), b"{}");
        assert!(!dir.join("tasks/habits.csv").exists(), "no habits baseline");
        assert_eq!(staged(state.path()), Some(dir));
    }

    #[test]
    fn no_baseline_stages_nothing_and_drops_an_old_staging() {
        let (root, cache, state) = (
            tempfile::tempdir().expect("a root"),
            tempfile::tempdir().expect("a baseline directory"),
            tempfile::tempdir().expect("a state directory"),
        );
        fs::create_dir_all(state.path().join(DIR)).expect("an old staging");

        assert_eq!(
            stage(root.path(), cache.path(), state.path()).expect("staged"),
            None
        );
        assert_eq!(staged(state.path()), None);
    }
}
