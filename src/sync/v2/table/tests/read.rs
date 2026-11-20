//! Reading a table: its cells, and every way it can be invalid.

use std::cell::Cell;
use std::fs;

use brain_sync::Value;
use brain_sync::table::{Cells, TableAdapter, TableError};

use super::{
    HABITS_CSV, Ids, TASKS, TASKS_PLAIN, Workspace, cell, field, read, rel, row, uuid, write,
};

#[test]
fn it_claims_its_own_table_only() {
    let workspace = Workspace::new();
    assert!(workspace.tasks().claims(&rel(TASKS)));
    assert!(!workspace.tasks().claims(&rel(HABITS_CSV)));
    assert!(workspace.habits().claims(&rel(HABITS_CSV)));
    assert!(!workspace.habits().claims(&rel("tasks/SCHEMA.json")));
}

#[test]
fn cells_are_rows_keyed_by_uuid_and_one_field_per_other_column() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    let cells = read(&workspace.tasks(), &workspace.root(), TASKS);
    assert_eq!(cells.get(&row(TASKS, 2)), Some(&Value::Present));
    assert_eq!(cell(&cells, &field(TASKS, 2, "task_id")), "T2");
    assert_eq!(cell(&cells, &field(TASKS, 2, "blocked_by")), "T1");
    assert_eq!(cell(&cells, &field(TASKS, 2, "notes")), "");
    assert!(!cells.contains_key(&field(TASKS, 2, "task_uuid")));
    // Three rows, each a `Row` and 23 fields.
    assert_eq!(cells.len(), 3 * 24);
}

#[test]
fn an_invalid_csv_is_reported_and_left_untouched() {
    let header = TASKS_PLAIN.lines().next().expect("a header");
    let first = TASKS_PLAIN.lines().nth(1).expect("a row");
    let cases = [
        ("too many cells", format!("{header}\n{first},extra\n")),
        (
            "a repeated task_uuid",
            format!("{header}\n{first}\n{first}\n"),
        ),
        (
            "no task_uuid column",
            "task_id,task_name\nT1,Order seed catalogue\n".to_owned(),
        ),
        ("an empty file", String::new()),
        (
            "a task_uuid that is not a UUID",
            format!("{header}\n{}\n", first.replacen(&uuid(3), "not-a-uuid", 1)),
        ),
    ];
    for (why, content) in cases {
        let workspace = Workspace::new();
        workspace.write(TASKS, &content);
        let adapter = workspace.tasks();
        assert!(
            matches!(
                adapter.read(&workspace.root(), &rel(TASKS)),
                Err(TableError::Invalid(_))
            ),
            "{why}: read"
        );
        let asked = Cell::new(false);
        let result = write(&adapter, &workspace.root(), TASKS, &Ids(vec![]), |_| {
            asked.set(true);
            Cells::new()
        });
        assert!(
            matches!(result, Err(TableError::Invalid(_))),
            "{why}: write"
        );
        assert!(!asked.get(), "{why}: decide was called");
        assert_eq!(
            workspace.read(TASKS).as_deref(),
            Some(content.as_str()),
            "{why}"
        );
    }
}

#[test]
fn a_table_is_invalid_while_the_task_schema_is_not_current() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    fs::remove_file(workspace.root().join("tasks/SCHEMA.json")).expect("remove the schema");
    let adapter = workspace.tasks();
    assert!(matches!(
        adapter.read(&workspace.root(), &rel(TASKS)),
        Err(TableError::Invalid(_))
    ));
    let result = write(&adapter, &workspace.root(), TASKS, &Ids(vec![]), |_| {
        Cells::new()
    });
    assert!(matches!(result, Err(TableError::Invalid(_))));
    assert_eq!(workspace.read(TASKS).as_deref(), Some(TASKS_PLAIN));
}

#[test]
fn an_absent_table_is_invalid_to_read_and_empty_to_decide() {
    let workspace = Workspace::new();
    let adapter = workspace.tasks();
    assert!(matches!(
        adapter.read(&workspace.root(), &rel(TASKS)),
        Err(TableError::Invalid(_))
    ));
    // The engine refuses it when the ledger knows rows of the table.
    let result = adapter.write(
        &workspace.root(),
        &rel(TASKS),
        &Ids(vec![]),
        &mut |current| {
            assert!(current.is_empty());
            Err(TableError::Invalid("the table is missing".to_owned()))
        },
    );
    assert!(matches!(result, Err(TableError::Invalid(_))));
    assert_eq!(workspace.read(TASKS), None);
    // A joining Mac that never had the file gets it created, with the
    // schema's header.
    let source = Workspace::new();
    source.write(TASKS, TASKS_PLAIN);
    let wanted = read(&source.tasks(), &source.root(), TASKS);
    let written = write(
        &adapter,
        &workspace.root(),
        TASKS,
        &Ids(vec![]),
        |current| {
            assert!(current.is_empty());
            wanted.clone()
        },
    )
    .expect("the table is created");
    assert_eq!(written, wanted);
    let created = workspace.read(TASKS).expect("a created table");
    assert_eq!(
        created.lines().next(),
        crate::workspace::TASKS_HEADER.lines().next()
    );
    assert_eq!(read(&adapter, &workspace.root(), TASKS), wanted);
}
