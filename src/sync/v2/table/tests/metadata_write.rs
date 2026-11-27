//! What a metadata write does besides laying out cells: removal, the derived
//! `tasks` key, temporary files and the task-store lock.

use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::time::Duration;

use brain_sync::table::{Cells, TableAdapter, TableError};

use super::metadata::{AREA, DOCUMENT, KITCHEN, NESTED, PAPER, adapter, edit, meta, read, write};
use super::{Ids, Workspace, rel, text};
use crate::tasks::store_lock::TaskStoreOwner;

#[test]
fn nothing_desired_removes_the_document_whatever_its_task_list() {
    // Clarification C2: a document exists only while some key has a winner
    // that is not `Deleted`, and a project's `tasks` is not a key the
    // engine knows.
    for document in [
        "{\"name\": \"a\"}\n",
        "{\"name\": \"a\", \"tasks\": []}\n",
        DOCUMENT,
    ] {
        for path in [KITCHEN, PAPER] {
            let workspace = Workspace::new();
            workspace.write(path, document);
            let written = write(&workspace, path, |_| Cells::new()).expect("the write succeeds");
            assert!(written.is_empty());
            assert_eq!(workspace.read(path), None, "{path}: {document:?}");
        }
    }
}

#[test]
fn a_tasks_cell_of_a_project_from_decide_is_ignored() {
    let workspace = Workspace::new();
    workspace.write(KITCHEN, DOCUMENT);
    let written = write(&workspace, KITCHEN, |current| {
        let mut wanted = edit(current, KITCHEN, &[("status", Some("\"done\""))]);
        wanted.insert(meta(KITCHEN, "tasks"), text("[\"T9\"]"));
        wanted
    })
    .expect("the write succeeds");
    assert!(
        !written.contains_key(&meta(KITCHEN, "tasks")),
        "{written:?}"
    );
    assert_eq!(
        written.get(&meta(KITCHEN, "status")),
        Some(&text("\"done\""))
    );
    // Both tables are absent, so the listed IDs are kept as they are.
    let file = workspace.read(KITCHEN).expect("the file");
    assert!(file.contains("\"tasks\": [\n    \"T1\"\n  ]"), "{file}");
    assert!(!file.contains("T9"), "{file}");
}

/// A project's `tasks` value that is not a list of IDs is kept as it is
/// while the other keys are written: it is never emptied of what it lists.
#[test]
fn a_malformed_task_list_of_a_project_is_kept_as_it_is() {
    for tasks in ["[\"T1\", 7]", "\"T1\"", "null"] {
        let workspace = Workspace::new();
        let document = format!("{{\n  \"status\": \"in-progress\",\n  \"tasks\": {tasks}\n}}\n");
        workspace.write(KITCHEN, &document);
        write(&workspace, KITCHEN, |current| {
            edit(current, KITCHEN, &[("status", Some("\"done\""))])
        })
        .expect("the write succeeds");
        assert_eq!(
            workspace.read(KITCHEN),
            Some(document.replace("in-progress", "done")),
            "{tasks}"
        );
    }
}

/// Plan unit M6.7b, RC1b: a document that is not a project's owns its
/// `tasks` key, written and removed like any other key, in its place.
#[test]
fn a_tasks_cell_of_another_document_is_written_like_any_key() {
    for path in [AREA, NESTED] {
        let workspace = Workspace::new();
        workspace.write(path, DOCUMENT);
        let written = write(&workspace, path, |current| {
            edit(current, path, &[("tasks", Some("[\"T9\"]"))])
        })
        .expect("the write succeeds");
        assert_eq!(
            written.get(&meta(path, "tasks")),
            Some(&text("[\"T9\"]")),
            "{path}"
        );
        assert_eq!(
            workspace.read(path).as_deref(),
            Some(DOCUMENT.replace("\"T1\"", "\"T9\"").as_str()),
            "{path}"
        );
        write(&workspace, path, |current| {
            edit(current, path, &[("tasks", None)])
        })
        .expect("the write succeeds");
        let file = workspace.read(path).expect("the file");
        assert!(!file.contains("\"tasks\""), "{path}: {file}");
    }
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
fn the_store_lock_is_held_only_inside_write() {
    let workspace = Workspace::new();
    workspace.write(AREA, DOCUMENT);
    let lock = workspace.context.paths().task_store_lock();
    let probe = |lock: &Path| TaskStoreOwner::acquire_path_within(lock, Duration::from_millis(50));
    let held = Cell::new(None);
    write(&workspace, AREA, |current| {
        held.set(Some(probe(&lock).is_err()));
        edit(current, AREA, &[("status", Some("\"done\""))])
    })
    .expect("the write succeeds");
    assert_eq!(held.get(), Some(true), "decide ran without the store lock");
    assert!(probe(&lock).is_ok(), "the store lock outlived write");
    assert_eq!(
        read(&workspace, AREA)
            .expect("valid")
            .and_then(|cells| cells.get(&meta(AREA, "status")).cloned()),
        Some(text("\"done\""))
    );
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

/// R4 inside the write: an editor saves after the adapter read the document
/// and before its rename or removal. The save stays and the write is `Busy`.
#[test]
fn a_save_between_the_read_and_the_rename_or_removal_is_kept() {
    let saved = "{\"status\": \"saved by the user\"}\n";
    for remove in [false, true] {
        let workspace = Workspace::new();
        workspace.write(AREA, DOCUMENT);
        let result = write(&workspace, AREA, |current| {
            workspace.write(AREA, saved);
            if remove {
                Cells::new()
            } else {
                edit(current, AREA, &[("status", Some("\"done\""))])
            }
        });
        assert!(
            matches!(result, Err(TableError::Busy)),
            "{remove}: {result:?}"
        );
        assert_eq!(workspace.read(AREA).as_deref(), Some(saved), "{remove}");
    }
}
