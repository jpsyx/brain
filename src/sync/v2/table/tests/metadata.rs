//! The project metadata adapter (plan unit M3.4): each top-level key of a
//! `.METADATA.json` except `tasks` is a `Meta` cell holding the value's
//! canonical JSON, and a write keeps the file's key order and every value it
//! does not change byte for byte.

use std::cell::Cell;
use std::fs;
use std::time::Duration;

use brain_sync::Target;
use brain_sync::table::{Cells, TableAdapter, TableError};

use super::{HABITS, HABITS_CSV, Ids, TASKS, TASKS_PLAIN, Workspace, rel, text};
use crate::sync::v2::table::{MetadataTable, adapters};
use crate::tasks::store_lock::TaskStoreOwner;

const AREA: &str = "areas/garden/.METADATA.json";
const KITCHEN: &str = "projects/kitchen-garden/.METADATA.json";
const PAPER: &str = "resources/soil/paper/.METADATA.json";

/// A document as a person or another tool leaves one: keys out of sorted
/// order, one value compact, `tasks` in the middle.
const DOCUMENT: &str = "{\n  \"name\": \"kitchen-garden\",\n  \"status\": \"in-progress\",\n  \"tasks\": [\n    \"T1\"\n  ],\n  \"links\": {\"zeta\": 1, \"alpha\": 2}\n}\n";

pub(super) fn meta(path: &str, key: &str) -> Target {
    Target::Meta {
        path: rel(path),
        key: key.to_owned(),
    }
}

fn adapter(workspace: &Workspace) -> MetadataTable {
    MetadataTable::new(&workspace.context)
}

fn read(workspace: &Workspace, path: &str) -> Result<Option<Cells>, TableError> {
    adapter(workspace).read(&workspace.root(), &rel(path))
}

fn write(
    workspace: &Workspace,
    path: &str,
    mut decide: impl FnMut(&Cells) -> Cells,
) -> Result<Cells, TableError> {
    adapter(workspace).write(
        &workspace.root(),
        &rel(path),
        &Ids(vec![]),
        &mut |current| Ok(decide(current)),
    )
}

/// `current` with each `(key, json)` set, and each `(key, None)` removed.
fn edit(current: &Cells, path: &str, edits: &[(&str, Option<&str>)]) -> Cells {
    let mut out = current.clone();
    for (key, json) in edits {
        match json {
            Some(json) => out.insert(meta(path, key), text(json)),
            None => out.remove(&meta(path, key)),
        };
    }
    out
}

#[test]
fn user_keys_are_cells_and_tasks_is_not() {
    let workspace = Workspace::new();
    workspace.write(AREA, DOCUMENT);
    let cells = read(&workspace, AREA)
        .expect("a valid document")
        .expect("a file");
    let expected: Cells = [
        (meta(AREA, "name"), text("\"kitchen-garden\"")),
        (meta(AREA, "status"), text("\"in-progress\"")),
        (meta(AREA, "links"), text("{\"alpha\":2,\"zeta\":1}")),
    ]
    .into_iter()
    .collect();
    assert_eq!(cells, expected);
    assert!(
        read(&workspace, "areas/none/.METADATA.json")
            .expect("an absent file is no error")
            .is_none()
    );
}

#[test]
fn an_unchanged_document_is_not_rewritten() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    workspace.write(HABITS_CSV, HABITS);
    // A project whose `tasks` list is stale: still untouched, since nothing
    // the engine decides changes.
    for path in [AREA, KITCHEN] {
        workspace.write(path, DOCUMENT);
        let inode = workspace.inode(path);
        let written = write(&workspace, path, Cells::clone).expect("the write succeeds");
        assert_eq!(Some(written), read(&workspace, path).expect("valid"));
        assert_eq!(workspace.read(path).as_deref(), Some(DOCUMENT), "{path}");
        assert_eq!(workspace.inode(path), inode, "{path}");
    }
}

#[test]
fn key_order_is_preserved_and_new_keys_are_appended() {
    let workspace = Workspace::new();
    workspace.write(AREA, DOCUMENT);
    let written = write(&workspace, AREA, |current| {
        edit(
            current,
            AREA,
            &[
                ("status", Some("\"done\"")),
                ("owner", Some("{\"a\":\"x\",\"b\":[1,2]}")),
                ("area", Some("\"home\"")),
            ],
        )
    })
    .expect("the write succeeds");
    let expected = "{\n  \"name\": \"kitchen-garden\",\n  \"status\": \"done\",\n  \"tasks\": [\n    \"T1\"\n  ],\n  \"links\": {\"zeta\": 1, \"alpha\": 2},\n  \"area\": \"home\",\n  \"owner\": {\n    \"a\": \"x\",\n    \"b\": [\n      1,\n      2\n    ]\n  }\n}\n";
    assert_eq!(workspace.read(AREA).as_deref(), Some(expected));
    assert_eq!(
        Some(written.clone()),
        read(&workspace, AREA).expect("valid")
    );
    assert_eq!(
        written.get(&meta(AREA, "owner")),
        Some(&text("{\"a\":\"x\",\"b\":[1,2]}"))
    );

    // An undesired key is dropped; the rest keep their place.
    write(&workspace, AREA, |current| {
        edit(current, AREA, &[("links", None)])
    })
    .expect("the write succeeds");
    let keys: Vec<String> = super::super::ordered_json::parse_object(
        workspace.read(AREA).expect("the file").as_bytes(),
    )
    .expect("an object")
    .into_iter()
    .map(|(key, _)| key)
    .collect();
    assert_eq!(keys, ["name", "status", "tasks", "area", "owner"]);
}

#[test]
fn invalid_json_is_reported_and_left_untouched() {
    for bad in [
        "{\"name\": ",
        "[1, 2]",
        "\"kitchen\"",
        "{\"name\": \"a\", \"name\": \"b\"}",
        // Canonical JSON refuses a float, so a document holding one cannot
        // be carried as cells.
        "{\"progress\": 0.5}",
        "{\"big\": 123456789012345678901234567890}",
    ] {
        let workspace = Workspace::new();
        workspace.write(AREA, bad);
        assert!(
            matches!(read(&workspace, AREA), Err(TableError::Invalid(_))),
            "{bad:?}"
        );
        let asked = Cell::new(false);
        let result = write(&workspace, AREA, |current| {
            asked.set(true);
            edit(current, AREA, &[("status", Some("\"done\""))])
        });
        assert!(matches!(result, Err(TableError::Invalid(_))), "{bad:?}");
        assert!(!asked.get(), "decide ran on an invalid document");
        assert_eq!(workspace.read(AREA).as_deref(), Some(bad));
    }
}

#[test]
fn a_write_refuses_a_value_read_would_reject() {
    for bad in [
        "0.5",
        "not json",
        "{\"a\":1,\"a\":2}",
        "{\"b\":1,\"a\":2}",
        "[1, 2]",
        "1e3",
        "",
    ] {
        let workspace = Workspace::new();
        workspace.write(AREA, DOCUMENT);
        let result = write(&workspace, AREA, |current| {
            edit(current, AREA, &[("status", Some(bad))])
        });
        assert!(matches!(result, Err(TableError::Invalid(_))), "{bad:?}");
        assert_eq!(workspace.read(AREA).as_deref(), Some(DOCUMENT), "{bad:?}");
    }
}

#[test]
fn nothing_desired_removes_a_document_without_a_task_list() {
    for document in ["{\"name\": \"a\"}\n", "{\"name\": \"a\", \"tasks\": []}\n"] {
        let workspace = Workspace::new();
        workspace.write(AREA, document);
        let written = write(&workspace, AREA, |_| Cells::new()).expect("the write succeeds");
        assert!(written.is_empty());
        assert_eq!(workspace.read(AREA), None, "{document:?}");
    }
}

#[test]
fn nothing_desired_keeps_a_task_list() {
    let workspace = Workspace::new();
    workspace.write(PAPER, DOCUMENT);
    let written = write(&workspace, PAPER, |_| Cells::new()).expect("the write succeeds");
    assert!(written.is_empty());
    assert_eq!(
        workspace.read(PAPER).as_deref(),
        Some("{\n  \"tasks\": [\n    \"T1\"\n  ]\n}\n")
    );
    assert_eq!(read(&workspace, PAPER).expect("valid"), Some(Cells::new()));
}

#[test]
fn a_project_write_regenerates_its_task_list() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    workspace.write(HABITS_CSV, HABITS);
    workspace.write(KITCHEN, DOCUMENT);
    write(&workspace, KITCHEN, |current| {
        edit(current, KITCHEN, &[("status", Some("\"done\""))])
    })
    .expect("the write succeeds");
    let expected = "{\n  \"name\": \"kitchen-garden\",\n  \"status\": \"done\",\n  \"tasks\": [\n    \"H1\",\n    \"T1\",\n    \"T2\",\n    \"T3\"\n  ],\n  \"links\": {\"zeta\": 1, \"alpha\": 2}\n}\n";
    assert_eq!(workspace.read(KITCHEN).as_deref(), Some(expected));

    // A project created by a write gets its list too, after its keys.
    let created = "archive/projects/kitchen-garden/.METADATA.json";
    write(&workspace, created, |_| {
        edit(
            &Cells::new(),
            created,
            &[("name", Some("\"kitchen-garden\""))],
        )
    })
    .expect("the write succeeds");
    let value: serde_json::Value =
        serde_json::from_str(&workspace.read(created).expect("created")).expect("JSON");
    assert_eq!(value["tasks"], serde_json::json!(["H1", "T1", "T2", "T3"]));
}

#[test]
fn an_unknown_task_table_keeps_its_listed_ids() {
    let workspace = Workspace::new();
    workspace.write(TASKS, "task_id,task_name\nT1,broken\n");
    workspace.write(HABITS_CSV, HABITS);
    workspace.write(
        KITCHEN,
        "{\"name\": \"kitchen-garden\", \"tasks\": [\"T44\", \"H9\"]}\n",
    );
    write(&workspace, KITCHEN, |current| {
        edit(current, KITCHEN, &[("status", Some("\"done\""))])
    })
    .expect("the write succeeds");
    let value: serde_json::Value =
        serde_json::from_str(&workspace.read(KITCHEN).expect("the file")).expect("JSON");
    assert_eq!(value["tasks"], serde_json::json!(["H1", "T44"]));
}

#[test]
fn a_write_sweeps_temporary_files_a_dead_write_left() {
    let workspace = Workspace::new();
    for (path, decide) in [(AREA, Some("\"done\"")), (PAPER, None::<&str>)] {
        workspace.write(path, "{\"status\": \"new\"}\n");
        let stale = workspace
            .root()
            .join(path)
            .with_file_name(".brain-sync-0123abcd.tmp");
        fs::write(&stale, "half a document").expect("a stale temporary file");
        write(&workspace, path, |current| {
            decide.map_or_else(Cells::new, |json| {
                edit(current, path, &[("status", Some(json))])
            })
        })
        .expect("the write succeeds");
        assert!(!stale.exists(), "{path}: the stale temporary file was kept");
    }
}

#[test]
fn a_busy_store_is_busy_and_writes_nothing() {
    let workspace = Workspace::new();
    workspace.write(AREA, DOCUMENT);
    let lock = workspace.context.paths().task_store_lock();
    let _owner = TaskStoreOwner::acquire_path(&lock).expect("own the store");
    let asked = Cell::new(false);
    let result = adapter(&workspace)
        .with_lock_timeout(Duration::from_millis(50))
        .write(&workspace.root(), &rel(AREA), &Ids(vec![]), &mut |_| {
            asked.set(true);
            Ok(Cells::new())
        });
    assert!(matches!(result, Err(TableError::Busy)), "{result:?}");
    assert!(!asked.get());
    assert_eq!(workspace.read(AREA).as_deref(), Some(DOCUMENT));
}

#[test]
fn the_adapters_claim_both_tables_and_every_metadata_document() {
    let workspace = Workspace::new();
    let all = adapters(&workspace.context);
    assert_eq!(all.len(), 3);
    let claimed = |path: &str| all.iter().filter(|a| a.claims(&rel(path))).count();
    for path in [TASKS, HABITS_CSV, KITCHEN, PAPER, ".METADATA.json"] {
        assert_eq!(claimed(path), 1, "{path}");
    }
    for path in [
        "notes.md",
        "projects/x/METADATA.json",
        "projects/x/a.METADATA.json",
        "projects/.METADATA.json/notes.md",
    ] {
        assert_eq!(claimed(path), 0, "{path}");
    }
}
