//! The task store's domain rules after a write: display-ID reconciliation,
//! the relationship rewrite, the habit duplicate rule, the ID counter and the
//! derived project task lists.

use brain_sync::table::Cells;
use brain_sync::{Target, Value};

use super::{
    HABITS, HABITS_CSV, Ids, TASKS, TASKS_PLAIN, Workspace, cell, field, read, row, text, uuid,
    with, write,
};
use crate::sync::csv_merge::{self, SchemaStatus};

/// A copy of fixture row `from` as row `n`, with the given field values.
fn copy(current: &Cells, table: &str, from: u32, n: u32, set: &[(&str, &str)]) -> Cells {
    let mut out = Cells::new();
    out.insert(row(table, n), Value::Present);
    for (target, value) in current {
        if let Target::Field {
            row, field: name, ..
        } = target
            && *row == uuid(from)
        {
            let value = set
                .iter()
                .find(|(column, _)| column == name)
                .map_or_else(|| value.clone(), |(_, value)| text(value));
            out.insert(field(table, n, name), value);
        }
    }
    out
}

fn tasks_with(current: &Cells, rows: &[Cells]) -> Cells {
    let mut out = current.clone();
    for cells in rows {
        out.extend(cells.clone());
    }
    out
}

#[test]
fn duplicate_display_ids_are_renumbered_past_every_id_ever_seen() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    let adapter = workspace.tasks();
    // T9 belonged to a row that has since been deleted.
    let history = Ids(vec!["T1", "T2", "T3", "T9"]);
    let written = write(&adapter, &workspace.root(), TASKS, &history, |current| {
        tasks_with(
            current,
            &[copy(current, TASKS, 3, 50, &[("task_id", "T3")])],
        )
    })
    .expect("the write succeeds");
    // The lower UUID keeps the display ID.
    assert_eq!(cell(&written, &field(TASKS, 3, "task_id")), "T3");
    assert_eq!(cell(&written, &field(TASKS, 50, "task_id")), "T10");
    assert_eq!(read(&adapter, &workspace.root(), TASKS), written);
}

#[test]
fn the_counter_is_raised_past_the_highest_id_ever_seen() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    let adapter = workspace.tasks();
    let edit = |current: &Cells| with(current, &[(field(TASKS, 1, "notes"), text("n"))]);
    write(&adapter, &workspace.root(), TASKS, &Ids(vec!["T9"]), edit).expect("a write");
    assert_eq!(
        workspace.read("tasks/.tasks_next_id").as_deref(),
        Some("10\n")
    );
    // A renumbered row's new ID counts too.
    write(
        &adapter,
        &workspace.root(),
        TASKS,
        &Ids(vec!["T9"]),
        |current| {
            tasks_with(
                current,
                &[copy(current, TASKS, 3, 50, &[("task_id", "T3")])],
            )
        },
    )
    .expect("a write");
    assert_eq!(
        workspace.read("tasks/.tasks_next_id").as_deref(),
        Some("11\n")
    );
    // A counter already past them is kept.
    workspace.write("tasks/.tasks_next_id", "40\n");
    let edit = |current: &Cells| with(current, &[(field(TASKS, 1, "notes"), text("m"))]);
    write(&adapter, &workspace.root(), TASKS, &Ids(vec!["T9"]), edit).expect("a write");
    assert_eq!(
        workspace.read("tasks/.tasks_next_id").as_deref(),
        Some("40\n")
    );
    // The habits table raises its own counter.
    workspace.write(HABITS_CSV, HABITS);
    let edit = |current: &Cells| with(current, &[(field(HABITS_CSV, 21, "notes"), text("n"))]);
    write(
        &workspace.habits(),
        &workspace.root(),
        HABITS_CSV,
        &Ids(vec!["H7"]),
        edit,
    )
    .expect("a write");
    assert_eq!(
        workspace.read("tasks/.habits_next_id").as_deref(),
        Some("8\n")
    );
}

#[test]
fn habit_duplicates_follow_the_existing_rule() {
    let workspace = Workspace::new();
    workspace.write(HABITS_CSV, HABITS);
    let adapter = workspace.habits();
    // The same occurrence of habit H1, spawned on another Mac and done there.
    let wanted = |current: &Cells| {
        tasks_with(
            current,
            &[copy(
                current,
                HABITS_CSV,
                21,
                30,
                &[
                    ("task_id", "H3"),
                    ("status", "done"),
                    ("completed_date", "2026-04-10"),
                    ("last_touched", "2026-04-10"),
                ],
            )],
        )
    };
    let written = write(
        &adapter,
        &workspace.root(),
        HABITS_CSV,
        &Ids(vec![]),
        wanted,
    )
    .expect("the write succeeds");

    // The rule applied directly to the same rows.
    let mut table = csv_merge::parse(HABITS, SchemaStatus::Current).expect("the fixture");
    let mut extra = table.rows[&uuid(21)].clone();
    for (column, value) in [
        ("task_uuid", uuid(30)),
        ("task_id", "H3".to_owned()),
        ("status", "done".to_owned()),
        ("completed_date", "2026-04-10".to_owned()),
        ("last_touched", "2026-04-10".to_owned()),
    ] {
        let index = table.column(column).expect("a column");
        extra[index] = value;
    }
    table.rows.insert(uuid(30), extra);
    let (removed, _) = csv_merge::dedupe_habit_occurrences(&mut table);
    assert_eq!(removed, 1);

    let mut expected = Cells::new();
    for (key, cells) in &table.rows {
        expected.insert(
            Target::Row {
                table: super::rel(HABITS_CSV),
                row: key.clone(),
            },
            Value::Present,
        );
        for (column, value) in table.header.iter().zip(cells) {
            if column != "task_uuid" {
                expected.insert(
                    Target::Field {
                        table: super::rel(HABITS_CSV),
                        row: key.clone(),
                        field: column.clone(),
                    },
                    text(value),
                );
            }
        }
    }
    assert_eq!(written, expected);
    assert_eq!(cell(&written, &field(HABITS_CSV, 21, "status")), "done");
    assert_eq!(read(&adapter, &workspace.root(), HABITS_CSV), written);
}

#[test]
fn relationships_follow_a_renumbered_id() {
    let workspace = Workspace::new();
    let lines: Vec<&str> = TASKS_PLAIN.lines().collect();
    // Local rows 60 (T5) and 61, which names it.
    let local_t5 = lines[1]
        .replacen(&uuid(3), &uuid(60), 1)
        .replacen("T3", "T5", 1);
    let local_ref = lines[1]
        .replacen(&uuid(3), &uuid(61), 1)
        .replacen("T3", "T6", 1)
        .replacen(",20m,,", ",20m,T5,", 1);
    workspace.write(
        TASKS,
        &format!("{}\n{local_t5}\n{local_ref}\n", lines[..4].join("\n")),
    );
    let adapter = workspace.tasks();
    let written = write(
        &adapter,
        &workspace.root(),
        TASKS,
        &Ids(vec![]),
        |current| {
            tasks_with(
                current,
                &[
                    // From another Mac: row 40, a second T3, and row 41, which
                    // names it.
                    copy(current, TASKS, 3, 40, &[("task_id", "T3")]),
                    copy(
                        current,
                        TASKS,
                        3,
                        41,
                        &[("task_id", "T7"), ("blocked_by", "T3"), ("see_also", "T3")],
                    ),
                    // From another Mac: row 55, a second T5, which keeps T5.
                    copy(current, TASKS, 3, 55, &[("task_id", "T5")]),
                ],
            )
        },
    )
    .expect("the write succeeds");
    // Row 40 is renumbered, and the references made beside it follow it.
    assert_eq!(cell(&written, &field(TASKS, 40, "task_id")), "T8");
    assert_eq!(cell(&written, &field(TASKS, 41, "blocked_by")), "T8");
    assert_eq!(cell(&written, &field(TASKS, 41, "see_also")), "T8");
    // A local reference to the T3 that keeps its ID is unchanged.
    assert_eq!(cell(&written, &field(TASKS, 2, "see_also")), "T3");
    // Local row 60 is renumbered, and the local reference follows it.
    assert_eq!(cell(&written, &field(TASKS, 55, "task_id")), "T5");
    assert_eq!(cell(&written, &field(TASKS, 60, "task_id")), "T9");
    assert_eq!(cell(&written, &field(TASKS, 61, "blocked_by")), "T9");
    assert_eq!(read(&adapter, &workspace.root(), TASKS), written);
}

#[test]
fn project_task_lists_are_regenerated_locally() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    workspace.write(HABITS_CSV, HABITS);
    let metadata = "projects/kitchen-garden/.METADATA.json";
    workspace.write(
        metadata,
        "{\n  \"name\": \"kitchen-garden\",\n  \"status\": \"active\",\n  \"tasks\": [\"T1\", \"T44\"]\n}\n",
    );
    let other = "archive/projects/old-shed/.METADATA.json";
    workspace.write(other, "{\"name\":\"old-shed\",\"tasks\":[\"T2\"]}\n");
    let adapter = workspace.tasks();
    write(
        &adapter,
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
    let tasks_of = |path: &str| -> Vec<String> {
        let value: serde_json::Value =
            serde_json::from_str(&workspace.read(path).expect("the metadata")).expect("JSON");
        assert!(value.get("name").is_some(), "{path} kept its keys");
        serde_json::from_value(value["tasks"].clone()).expect("a list of IDs")
    };
    // Habits name projects too, and their IDs stay in the list.
    assert_eq!(tasks_of(metadata), ["H1", "T1", "T2", "T3"]);
    assert_eq!(tasks_of(other), ["T4"]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&workspace.read(metadata).expect("metadata"))
            .expect("JSON")["status"],
        "active"
    );
}
