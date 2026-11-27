//! Plan unit M6.7b, RC1c: when the runner starts, every project's `tasks`
//! list is regenerated from the tables as they are on disk, as the legacy
//! sync did on each sync. A Mac that installs a project's document derives
//! its list, so a list left stale or missing on another Mac must not stay.
//! Only a document whose list differs is written.

use std::fs;
use std::os::unix::fs::symlink;
use std::time::Duration;

use brain_sync::table::TableError;

use super::super::projects::regenerate_from_disk;
use super::{HABITS, HABITS_CSV, TASKS, TASKS_PLAIN, Workspace};
use crate::tasks::store_lock::TaskStoreOwner;

const KITCHEN: &str = "projects/kitchen-garden/.METADATA.json";
const BARE: &str = "archive/projects/empty-bed/.METADATA.json";
const BY_HAND: &str = "projects/old-shed/.METADATA.json";
const AREA: &str = "areas/garden/.METADATA.json";
const WAIT: Duration = Duration::from_secs(5);

#[test]
fn only_lists_that_differ_are_rewritten_at_start() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    workspace.write(HABITS_CSV, HABITS);
    // Stale: no task is T44, and H1, T2 and T3 are missing.
    workspace.write(
        KITCHEN,
        "{\n  \"name\": \"kitchen-garden\",\n  \"tasks\": [\n    \"T1\",\n    \"T44\"\n  ],\n  \"status\": \"active\"\n}\n",
    );
    // No list at all.
    workspace.write(BARE, "{\n  \"name\": \"empty-bed\"\n}\n");
    // Written by hand, with the list the tables give it.
    let by_hand = "{\n    \"name\": \"old-shed\",\n    \"tasks\": []\n}";
    workspace.write(BY_HAND, by_hand);
    // Not a project: its `tasks` key is its own.
    let area = "{\"name\": \"garden\", \"tasks\": [\"T9\"]}";
    workspace.write(AREA, area);
    let inodes = [BY_HAND, AREA].map(|path| workspace.inode(path));

    let written = regenerate_from_disk(&workspace.context, WAIT).expect("the store is free");

    assert_eq!(written, 2);
    // Only the list changes: key order and every other value are kept.
    assert_eq!(
        workspace.read(KITCHEN).as_deref(),
        Some(
            "{\n  \"name\": \"kitchen-garden\",\n  \"tasks\": [\n    \"H1\",\n    \"T1\",\n    \"T2\",\n    \"T3\"\n  ],\n  \"status\": \"active\"\n}\n"
        )
    );
    assert_eq!(
        workspace.read(BARE).as_deref(),
        Some("{\n  \"name\": \"empty-bed\",\n  \"tasks\": []\n}\n")
    );
    assert_eq!(workspace.read(BY_HAND).as_deref(), Some(by_hand));
    assert_eq!(workspace.read(AREA).as_deref(), Some(area));
    assert_eq!([BY_HAND, AREA].map(|path| workspace.inode(path)), inodes);
    // Once is enough: a second start writes nothing.
    assert_eq!(
        regenerate_from_disk(&workspace.context, WAIT).expect("the store is free"),
        0
    );
}

#[test]
fn a_busy_store_regenerates_nothing() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    let stale = "{\"name\": \"kitchen-garden\", \"tasks\": []}\n";
    workspace.write(KITCHEN, stale);
    let lock = workspace.context.paths().task_store_lock();
    let _owner = TaskStoreOwner::acquire_path(&lock).expect("own the store");
    let result = regenerate_from_disk(&workspace.context, Duration::from_millis(50));
    assert!(matches!(result, Err(TableError::Busy)), "{result:?}");
    assert_eq!(workspace.read(KITCHEN).as_deref(), Some(stale));
}

/// The engine never writes through a link, and neither does the
/// regeneration: a linked project directory or document is left alone.
#[test]
fn a_linked_project_or_document_is_never_regenerated() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    let outside = tempfile::tempdir().expect("a directory outside the root");
    let stale = "{\"name\": \"kitchen-garden\", \"tasks\": []}\n";
    let target = outside.path().join(".METADATA.json");
    fs::write(&target, stale).expect("a document outside the root");
    let root = workspace.root();
    fs::create_dir_all(root.join("projects/old-shed")).expect("a project directory");
    symlink(outside.path(), root.join("projects/kitchen-garden")).expect("a linked project");
    symlink(&target, root.join(BY_HAND)).expect("a linked document");

    let written = regenerate_from_disk(&workspace.context, WAIT).expect("the store is free");

    assert_eq!(written, 0);
    assert_eq!(fs::read_to_string(&target).ok().as_deref(), Some(stale));
    assert!(
        fs::symlink_metadata(root.join(BY_HAND))
            .expect("the link")
            .file_type()
            .is_symlink()
    );
}
