//! Writing a table: what an empty table keeps, and the task-store lock.

use std::cell::Cell;
use std::path::Path;
use std::time::Duration;

use brain_sync::table::{Cells, TableError};

use super::{Ids, TASKS, TASKS_PLAIN, Workspace, field, read, text, uuid, with, write};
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

#[test]
fn an_absent_table_is_created_with_the_columns_its_cells_have() {
    // A source table without `linear_issue`, and with `see_also` moved.
    let mut source_table = String::new();
    for line in TASKS_PLAIN.lines() {
        let mut cells: Vec<String> = csv::ReaderBuilder::new()
            .has_headers(false)
            .from_reader(line.as_bytes())
            .records()
            .next()
            .expect("a record")
            .expect("a valid record")
            .iter()
            .map(str::to_owned)
            .collect();
        cells.remove(22);
        let see_also = cells.remove(11);
        cells.push(see_also);
        source_table.push_str(&cells.join(","));
        source_table.push('\n');
    }
    assert!(source_table.starts_with("task_uuid,task_id,"));
    assert!(!source_table.contains("linear_issue"));
    let source = Workspace::new();
    source.write(TASKS, &source_table);
    let wanted = read(&source.tasks(), &source.root(), TASKS);

    let workspace = Workspace::new();
    let adapter = workspace.tasks();
    let written = write(&adapter, &workspace.root(), TASKS, &Ids(vec![]), |_| {
        wanted.clone()
    })
    .expect("the table is created");
    assert_eq!(written, wanted, "no column was added");
    let header = workspace.read(TASKS).expect("a created table");
    let header = header.lines().next().expect("a header");
    // The schema's order, without the missing column.
    let expected: Vec<&str> = TASKS_PLAIN
        .lines()
        .next()
        .expect("a header")
        .split(',')
        .filter(|column| *column != "linear_issue")
        .collect();
    assert_eq!(header, expected.join(","));
}

#[test]
fn a_write_read_would_call_invalid_is_refused_unwritten() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    let adapter = workspace.tasks();
    // A row key from another Mac that is not a canonical UUID.
    let upper = uuid(1).to_uppercase();
    let result = write(
        &adapter,
        &workspace.root(),
        TASKS,
        &Ids(vec![]),
        |current| {
            let mut wanted = current.clone();
            wanted.insert(
                brain_sync::Target::Row {
                    table: super::rel(TASKS),
                    row: upper.clone(),
                },
                brain_sync::Value::Present,
            );
            wanted
        },
    );
    assert!(matches!(result, Err(TableError::Invalid(_))));
    assert_eq!(workspace.read(TASKS).as_deref(), Some(TASKS_PLAIN));

    // A column the schema does not know, while it keeps no unknown columns.
    let schema = workspace.read("tasks/SCHEMA.json").expect("the schema");
    let strict = schema.replacen(
        "\"forward_compatible_columns\": true",
        "\"forward_compatible_columns\": false",
        1,
    );
    assert_ne!(schema, strict);
    workspace.write("tasks/SCHEMA.json", &strict);
    let result = write(
        &adapter,
        &workspace.root(),
        TASKS,
        &Ids(vec![]),
        |current| with(current, &[(field(TASKS, 1, "mood"), text("sunny"))]),
    );
    assert!(matches!(result, Err(TableError::Invalid(_))));
    assert_eq!(workspace.read(TASKS).as_deref(), Some(TASKS_PLAIN));
}

/// R4 inside the write: an editor saves after the adapter read the table
/// and before its rename. The save stays and the write is `Busy`.
#[test]
fn a_save_between_the_read_and_the_rename_is_kept() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    let saved = TASKS_PLAIN.replacen('\n', "\n\n", 1);
    let adapter = workspace.tasks();
    let result = write(
        &adapter,
        &workspace.root(),
        TASKS,
        &Ids(vec![]),
        |current| {
            workspace.write(TASKS, &saved);
            with(
                current,
                &[(field(TASKS, 1, "notes"), text("from the engine"))],
            )
        },
    );
    assert!(matches!(result, Err(TableError::Busy)), "{result:?}");
    assert_eq!(workspace.read(TASKS).as_deref(), Some(saved.as_str()));
    let left: Vec<_> = std::fs::read_dir(workspace.root().join("tasks"))
        .expect("list")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".brain-sync-")
        })
        .collect();
    assert!(left.is_empty(), "{left:?}");
}
