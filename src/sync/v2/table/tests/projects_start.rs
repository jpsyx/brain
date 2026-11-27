//! Plan unit M6.7b, RC1c: when the runner starts, every project's `tasks`
//! list is regenerated from the tables as they are on disk, as the legacy
//! sync did on each sync. A Mac that installs a project's document derives
//! its list, so a list left stale or missing on another Mac must not stay.
//! Only a document whose list differs is written.

use std::fs;
use std::os::unix::fs::symlink;
use std::time::{Duration, SystemTime};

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

/// A regenerated list is no edit of the document: the engine dates a key
/// edit it captures by the file's modification time, so a rewrite dated now
/// would make an older key edit saved beside a stale list beat a newer one
/// from another Mac. The file keeps its time, to the nanosecond.
#[test]
fn a_regenerated_list_keeps_the_documents_modification_time() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    workspace.write(
        KITCHEN,
        "{\"name\": \"kitchen-garden\", \"tasks\": [\"T44\"], \"status\": \"active\"}\n",
    );
    let edited = SystemTime::UNIX_EPOCH + Duration::from_nanos(1_600_000_000_123_456_789);
    workspace.set_modified(KITCHEN, edited);

    let written = regenerate_from_disk(&workspace.context, WAIT).expect("the store is free");

    assert_eq!(written, 1);
    let file = workspace.read(KITCHEN).expect("the document");
    assert!(file.contains("\"T1\""), "{file}");
    assert_eq!(workspace.modified(KITCHEN), edited);
}

/// A `tasks` value that is not a list of IDs is not one Brain wrote: the
/// document is left as it is, never emptied of what it lists, and every
/// other project's list is still regenerated.
#[test]
fn a_malformed_list_is_left_alone_and_the_others_are_regenerated() {
    let workspace = Workspace::new();
    // No habit table: the habit IDs a list holds are unknown.
    workspace.write(TASKS, TASKS_PLAIN);
    let mixed = "{\"name\": \"kitchen-garden\", \"tasks\": [\"H1\", 7]}\n";
    let single = "{\"name\": \"old-shed\", \"tasks\": \"H1\"}\n";
    workspace.write(KITCHEN, mixed);
    workspace.write(BY_HAND, single);
    workspace.write(BARE, "{\n  \"name\": \"empty-bed\"\n}\n");

    let written = regenerate_from_disk(&workspace.context, WAIT).expect("the store is free");

    assert_eq!(written, 1);
    assert_eq!(workspace.read(KITCHEN).as_deref(), Some(mixed));
    assert_eq!(workspace.read(BY_HAND).as_deref(), Some(single));
    assert_eq!(
        workspace.read(BARE).as_deref(),
        Some("{\n  \"name\": \"empty-bed\",\n  \"tasks\": []\n}\n")
    );
}

/// A project document is the path Brain writes, letter for letter, as the
/// metadata adapter compares it. On a disk that ignores case, `projects/`
/// also opens `Projects/`, whose documents own their `tasks` key and sync
/// it, so the regeneration must not write a derived list there. On a disk
/// that respects case these paths are other paths anyway.
#[test]
fn a_folder_or_document_cased_otherwise_is_never_regenerated() {
    let stale = "{\"name\": \"kitchen-garden\", \"tasks\": []}\n";
    for path in [
        "Projects/kitchen-garden/.METADATA.json",
        "archive/Projects/kitchen-garden/.METADATA.json",
        "Archive/projects/kitchen-garden/.METADATA.json",
        "projects/kitchen-garden/.metadata.json",
    ] {
        let workspace = Workspace::new();
        workspace.write(TASKS, TASKS_PLAIN);
        workspace.write(path, stale);

        let written = regenerate_from_disk(&workspace.context, WAIT).expect("the store is free");

        assert_eq!(written, 0, "{path}");
        assert_eq!(workspace.read(path).as_deref(), Some(stale), "{path}");
    }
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
