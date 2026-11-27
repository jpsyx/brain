//! The task store's domain rules after a write: display-ID reconciliation,
//! the relationship rewrite, the habit duplicate rule and the ID counter.

use brain_sync::table::Cells;
use brain_sync::{Target, Value};

use super::{
    HABITS, HABITS_CSV, Ids, TASKS, TASKS_PLAIN, Workspace, cell, field, read, row, text, uuid,
    with, write,
};
use crate::sync::csv_merge::{self, SchemaStatus};

/// A copy of fixture row `from` as row `n`, with the given field values.
pub(super) fn copy(current: &Cells, table: &str, from: u32, n: u32, set: &[(&str, &str)]) -> Cells {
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

/// The cells of `content` as a table at `path`, read through a scratch
/// workspace: what the store holds when another Mac wrote that file.
fn cells_of(path: &str, content: &str) -> Cells {
    let source = Workspace::new();
    source.write(path, content);
    let adapter = if path == TASKS {
        source.tasks()
    } else {
        source.habits()
    };
    read(&adapter, &source.root(), path)
}

/// `content` with `extra` rows appended, each a copy of the line of fixture
/// row `from` as row `n` with its first `from_id` replaced by `id`.
fn plus_copies(content: &str, extra: &[(u32, u32, &str, &str)]) -> String {
    let mut out = content.to_owned();
    for (from, n, from_id, id) in extra {
        let line = content
            .lines()
            .find(|line| line.starts_with(&uuid(*from)))
            .expect("a fixture row");
        let copied = line.replacen(&uuid(*from), &uuid(*n), 1).replacen(
            &format!(",{from_id},"),
            &format!(",{id},"),
            1,
        );
        out.push_str(&copied);
        out.push('\n');
    }
    out
}

/// M6.7d (a): a Mac that installs a table whose rows all arrive together, as
/// a joining Mac does, writes the store's cells as they are. A display ID
/// two of them share, or an empty one, came that way from the Mac that
/// wrote the file, which keeps it; renumbering it here would make the two
/// Macs differ and publish an edit no one made.
#[test]
fn a_duplicate_display_id_that_arrives_whole_is_written_as_it_is() {
    let store = plus_copies(
        TASKS_PLAIN,
        &[(3, 50, "T3", "T3"), (3, 60, "T3", ""), (3, 61, "T3", "")],
    );
    let wanted = cells_of(TASKS, &store);
    let workspace = Workspace::new();
    let header = TASKS_PLAIN.lines().next().expect("a header");
    workspace.write(TASKS, &format!("{header}\n"));
    let adapter = workspace.tasks();
    let written = write(&adapter, &workspace.root(), TASKS, &Ids(vec![]), |_| {
        wanted.clone()
    })
    .expect("the write succeeds");
    assert_eq!(written, wanted);
    assert_eq!(read(&adapter, &workspace.root(), TASKS), wanted);
    assert_eq!(
        workspace.read("tasks/.tasks_next_id").as_deref(),
        Some("4\n"),
        "the counter still passes every display ID"
    );
}

/// M6.7d (a): a write that brings no row together with another under one
/// display ID leaves a duplicate the file already holds as it is.
#[test]
fn a_duplicate_display_id_the_file_holds_stays_through_an_unrelated_write() {
    let workspace = Workspace::new();
    workspace.write(
        TASKS,
        &plus_copies(
            TASKS_PLAIN,
            &[(3, 50, "T3", "T3"), (3, 60, "T3", ""), (3, 61, "T3", "")],
        ),
    );
    let adapter = workspace.tasks();
    let edit = |current: &Cells| with(current, &[(field(TASKS, 1, "notes"), text("n"))]);
    let written = write(&adapter, &workspace.root(), TASKS, &Ids(vec![]), edit).expect("a write");
    assert_eq!(cell(&written, &field(TASKS, 3, "task_id")), "T3");
    assert_eq!(cell(&written, &field(TASKS, 50, "task_id")), "T3");
    assert_eq!(cell(&written, &field(TASKS, 60, "task_id")), "");
    assert_eq!(cell(&written, &field(TASKS, 61, "task_id")), "");
    assert_eq!(cell(&written, &field(TASKS, 1, "notes")), "n");
}

/// M6.7d (a): the habit duplicate rule folds occurrences a write brings
/// together; two the store already holds as one Mac wrote them arrive
/// together on a joining Mac and are written as they are.
#[test]
fn habit_duplicates_that_arrive_whole_are_written_as_they_are() {
    let store = plus_copies(HABITS, &[(21, 30, "H1", "H3")]);
    let wanted = cells_of(HABITS_CSV, &store);
    let workspace = Workspace::new();
    let header = HABITS.lines().next().expect("a header");
    workspace.write(HABITS_CSV, &format!("{header}\n"));
    let adapter = workspace.habits();
    let written = write(
        &adapter,
        &workspace.root(),
        HABITS_CSV,
        &Ids(vec![]),
        |_| wanted.clone(),
    )
    .expect("the write succeeds");
    assert_eq!(written, wanted);
    assert_eq!(read(&adapter, &workspace.root(), HABITS_CSV), wanted);
}
