//! The derived `tasks` list of each project's `.METADATA.json`, regenerated
//! after a table write: from both tables while both are valid; while the
//! other one is absent or invalid, only the written table's own IDs change.

use std::time::{Duration, SystemTime};

use brain_sync::table::Cells;

use super::rules::copy;
use super::{HABITS, HABITS_CSV, Ids, TASKS, TASKS_PLAIN, Workspace, field, text, with, write};

const KITCHEN: &str = "projects/kitchen-garden/.METADATA.json";
const SHED: &str = "archive/projects/old-shed/.METADATA.json";

/// A project document as Brain writes one, its keys out of sorted order.
fn metadata(tasks: &[&str]) -> String {
    format!(
        "{{\n  \"name\": \"kitchen-garden\",\n  \"status\": \"active\",\n  \"tasks\": {},\n  \"links\": {{\"zeta\": 1, \"alpha\": 2}}\n}}\n",
        list(tasks)
    )
}

/// A list of IDs as a pretty printer writes it one level deep.
fn list(ids: &[&str]) -> String {
    if ids.is_empty() {
        return "[]".to_owned();
    }
    let items: Vec<String> = ids.iter().map(|id| format!("    \"{id}\"")).collect();
    format!("[\n{}\n  ]", items.join(",\n"))
}

fn tasks_of(workspace: &Workspace, path: &str) -> Vec<String> {
    let value: serde_json::Value =
        serde_json::from_str(&workspace.read(path).expect("the metadata")).expect("JSON");
    serde_json::from_value(value["tasks"].clone()).expect("a list of IDs")
}

/// A tasks write that edits a note and adds T4 to `old-shed`.
fn edit_tasks(workspace: &Workspace) {
    write(
        &workspace.tasks(),
        &workspace.root(),
        TASKS,
        &Ids(vec![]),
        |current| {
            let mut wanted = with(current, &[(field(TASKS, 1, "notes"), text("n"))]);
            wanted.extend(copy(
                current,
                TASKS,
                3,
                70,
                &[("task_id", "T4"), ("project", "old-shed")],
            ));
            wanted
        },
    )
    .expect("the write succeeds");
}

#[test]
fn project_task_lists_are_regenerated_locally() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    workspace.write(HABITS_CSV, HABITS);
    workspace.write(KITCHEN, &metadata(&["T1", "T44"]));
    workspace.write(SHED, "{\"name\":\"old-shed\",\"tasks\":[\"T2\"]}\n");
    edit_tasks(&workspace);
    // Habits name projects too, and their IDs stay in the list. Only the
    // list changed: key order and every other byte are kept.
    assert_eq!(
        workspace.read(KITCHEN),
        Some(metadata(&["H1", "T1", "T2", "T3"]))
    );
    assert_eq!(tasks_of(&workspace, SHED), ["T4"]);
}

/// Plan unit M6.7b, RC1a: a project's document always carries a list, as
/// Brain's own writers give it, even one no task names.
#[test]
fn a_project_without_a_list_gains_one_even_when_empty() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    workspace.write(HABITS_CSV, HABITS);
    let bare = "projects/empty-bed/.METADATA.json";
    workspace.write(bare, "{\n  \"name\": \"empty-bed\"\n}\n");
    edit_tasks(&workspace);
    assert_eq!(
        workspace.read(bare).as_deref(),
        Some("{\n  \"name\": \"empty-bed\",\n  \"tasks\": []\n}\n")
    );
}

/// A list regenerated after a table write is no edit of its document: the
/// file keeps the modification time the engine dates its key edits by.
#[test]
fn a_regenerated_list_keeps_the_documents_modification_time() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    workspace.write(HABITS_CSV, HABITS);
    workspace.write(KITCHEN, &metadata(&["T1"]));
    let edited = SystemTime::UNIX_EPOCH + Duration::from_nanos(1_600_000_000_123_456_789);
    workspace.set_modified(KITCHEN, edited);
    edit_tasks(&workspace);
    assert_eq!(
        workspace.read(KITCHEN),
        Some(metadata(&["H1", "T1", "T2", "T3"]))
    );
    assert_eq!(workspace.modified(KITCHEN), edited);
}

#[test]
fn an_unchanged_task_list_leaves_the_file_untouched() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    workspace.write(HABITS_CSV, HABITS);
    // Compact, keys unsorted, and already the right list.
    let compact = "{\"tasks\":[\"H1\",\"T1\",\"T2\",\"T3\"],\"name\":\"kitchen-garden\"}";
    workspace.write(KITCHEN, compact);
    let inode = workspace.inode(KITCHEN);
    let edit = |current: &Cells| with(current, &[(field(TASKS, 1, "notes"), text("n"))]);
    write(
        &workspace.tasks(),
        &workspace.root(),
        TASKS,
        &Ids(vec![]),
        edit,
    )
    .expect("the write succeeds");
    assert_eq!(workspace.read(KITCHEN).as_deref(), Some(compact));
    assert_eq!(workspace.inode(KITCHEN), inode);
}

#[test]
fn an_absent_or_invalid_other_table_keeps_its_ids_listed() {
    for habits in [None, Some("task_id,task_name\nH1,broken\n")] {
        let workspace = Workspace::new();
        workspace.write(TASKS, TASKS_PLAIN);
        if let Some(content) = habits {
            workspace.write(HABITS_CSV, content);
        }
        workspace.write(KITCHEN, &metadata(&["H1", "H9", "T1", "T44"]));
        edit_tasks(&workspace);
        // The habit IDs are unknown, never dropped; the task IDs follow the
        // table just written.
        assert_eq!(
            workspace.read(KITCHEN),
            Some(metadata(&["H1", "H9", "T1", "T2", "T3"])),
            "{habits:?}"
        );
    }
}

#[test]
fn a_habits_write_regenerates_the_lists() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    workspace.write(HABITS_CSV, HABITS);
    workspace.write(KITCHEN, &metadata(&["T1"]));
    write(
        &workspace.habits(),
        &workspace.root(),
        HABITS_CSV,
        &Ids(vec![]),
        |current| {
            let mut wanted = current.clone();
            wanted.extend(copy(
                current,
                HABITS_CSV,
                21,
                31,
                &[("task_id", "H3"), ("due_date", "2026-04-11")],
            ));
            wanted
        },
    )
    .expect("the write succeeds");
    assert_eq!(
        workspace.read(KITCHEN),
        Some(metadata(&["H1", "H3", "T1", "T2", "T3"]))
    );
}

#[test]
fn an_id_no_table_owns_is_dropped_while_both_tables_are_valid() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    workspace.write(HABITS_CSV, HABITS);
    workspace.write(KITCHEN, &metadata(&["T1", "X7"]));
    edit_tasks(&workspace);
    assert_eq!(
        workspace.read(KITCHEN),
        Some(metadata(&["H1", "T1", "T2", "T3"]))
    );
}
