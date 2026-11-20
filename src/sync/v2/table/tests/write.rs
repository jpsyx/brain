//! Writing a table: what an empty table keeps, and the task-store lock.

use std::cell::Cell;
use std::path::Path;
use std::time::Duration;

use brain_sync::table::{Cells, TableError};

use super::{Ids, TASKS, TASKS_PLAIN, Workspace, field, read, text, with, write};
use crate::tasks::store_lock::TaskStoreOwner;

#[test]
fn removing_every_row_keeps_the_header() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    let adapter = workspace.tasks();
    let written = write(&adapter, &workspace.root(), TASKS, &Ids(vec![]), |_| {
        Cells::new()
    })
    .expect("the write succeeds");
    assert!(written.is_empty());
    let header = TASKS_PLAIN.lines().next().expect("a header");
    assert_eq!(workspace.read(TASKS), Some(format!("{header}\n")));
    assert_eq!(read(&adapter, &workspace.root(), TASKS), Cells::new());
}

#[test]
fn the_store_lock_is_held_only_inside_write() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    let lock = workspace.context.paths().task_store_lock();
    let probe = |lock: &Path| TaskStoreOwner::acquire_path_within(lock, Duration::from_millis(50));
    let adapter = workspace.tasks();
    let held = Cell::new(None);
    write(
        &adapter,
        &workspace.root(),
        TASKS,
        &Ids(vec![]),
        |current| {
            held.set(Some(probe(&lock).is_err()));
            with(current, &[(field(TASKS, 1, "notes"), text("inside"))])
        },
    )
    .expect("the write succeeds");
    assert_eq!(held.get(), Some(true), "decide ran without the store lock");
    assert!(probe(&lock).is_ok(), "the store lock outlived write");
    assert!(workspace.home().join(".cache").is_dir());
}

#[test]
fn a_busy_store_is_busy_and_writes_nothing() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    let lock = workspace.context.paths().task_store_lock();
    let _owner = TaskStoreOwner::acquire_path(&lock).expect("own the store");
    let adapter = workspace
        .tasks()
        .with_lock_timeout(Duration::from_millis(50));
    let asked = Cell::new(false);
    let result = write(&adapter, &workspace.root(), TASKS, &Ids(vec![]), |_| {
        asked.set(true);
        Cells::new()
    });
    assert!(matches!(result, Err(TableError::Busy)));
    assert!(!asked.get());
    assert_eq!(workspace.read(TASKS).as_deref(), Some(TASKS_PLAIN));
}
