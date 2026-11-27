//! Plan unit M6.7d: the display-ID and habit duplicate rules rework only the
//! rows a write brings together (`rules::brought_together`).

use brain_sync::Target;
use brain_sync::table::Cells;

use super::rules::{copy, tasks_with};
use super::{
    HABITS, HABITS_CSV, Ids, TASKS, TASKS_PLAIN, Workspace, cell, field, read, row, text, uuid,
    with, write,
};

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

/// M6.7d review: rows without a display ID share none, so a write renumbers
/// neither an ID-less row the file holds nor one arriving beside it. The
/// held row has the higher UUID: grouping them under the empty ID renumbered
/// it, a row nobody touched, and every receiving Mac published that edit.
#[test]
fn id_less_rows_are_never_renumbered_by_a_write() {
    let workspace = Workspace::new();
    workspace.write(TASKS, &plus_copies(TASKS_PLAIN, &[(3, 61, "T3", "")]));
    let adapter = workspace.tasks();
    let current = read(&adapter, &workspace.root(), TASKS);
    let wanted = tasks_with(
        &current,
        &[copy(&current, TASKS, 3, 60, &[("task_id", "")])],
    );
    let written = write(&adapter, &workspace.root(), TASKS, &Ids(vec![]), |_| {
        wanted.clone()
    })
    .expect("the write succeeds");
    assert_eq!(written, wanted);
    assert_eq!(cell(&written, &field(TASKS, 61, "task_id")), "");
    assert_eq!(read(&adapter, &workspace.root(), TASKS), wanted);
}

/// M6.7d review: a habit row with neither a name nor a due date names no
/// occurrence, so a write never folds one into another.
#[test]
fn habit_rows_without_a_name_or_due_date_are_never_folded() {
    let workspace = Workspace::new();
    workspace.write(HABITS_CSV, HABITS);
    let adapter = workspace.habits();
    let blank = |current: &Cells, n: u32, id: &str| {
        copy(
            current,
            HABITS_CSV,
            22,
            n,
            &[("task_id", id), ("task_name", ""), ("due_date", "")],
        )
    };
    write(
        &adapter,
        &workspace.root(),
        HABITS_CSV,
        &Ids(vec![]),
        |current| tasks_with(current, &[blank(current, 31, "H5")]),
    )
    .expect("the file holds one");
    let current = read(&adapter, &workspace.root(), HABITS_CSV);
    let wanted = tasks_with(&current, &[blank(&current, 30, "H6")]);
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

/// The number of rows in `cells`.
fn rows(cells: &Cells) -> usize {
    cells
        .keys()
        .filter(|target| matches!(target, Target::Row { .. }))
        .count()
}

/// M6.7d review (a): a held row that collides with an arriving one and loses
/// on UUID is renumbered past every display ID ever seen; the arriving row
/// keeps the ID and nothing else changes.
#[test]
fn a_held_row_that_loses_on_uuid_is_renumbered() {
    let workspace = Workspace::new();
    workspace.write(TASKS, &plus_copies(TASKS_PLAIN, &[(3, 60, "T3", "T4")]));
    let adapter = workspace.tasks();
    let current = read(&adapter, &workspace.root(), TASKS);
    let wanted = tasks_with(
        &current,
        &[copy(&current, TASKS, 3, 40, &[("task_id", "T4")])],
    );
    let history = Ids(vec!["T7"]);
    let written = write(&adapter, &workspace.root(), TASKS, &history, |_| {
        wanted.clone()
    })
    .expect("the write succeeds");
    assert_eq!(
        written,
        with(&wanted, &[(field(TASKS, 60, "task_id"), text("T8"))])
    );
    assert_eq!(read(&adapter, &workspace.root(), TASKS), written);
    assert_eq!(
        workspace.read("tasks/.tasks_next_id").as_deref(),
        Some("9\n")
    );
}

/// M6.7d review (b): when a row arrives under a display ID the file already
/// holds twice, the write brings all three together and the rule sees the
/// whole group, as the legacy merge does: the lowest UUID keeps the ID and
/// the others, the held duplicate among them, are renumbered in UUID order.
/// A held reference to that ID names the later UUID, as the legacy
/// `display_identities` resolves a duplicate, so it follows the held
/// duplicate. The Mac that holds all three receives those edits as they are.
#[test]
fn a_row_arriving_at_a_held_duplicate_reworks_the_whole_group() {
    let held = plus_copies(TASKS_PLAIN, &[(3, 50, "T3", "T3")]);
    let workspace = Workspace::new();
    workspace.write(TASKS, &held);
    let adapter = workspace.tasks();
    let current = read(&adapter, &workspace.root(), TASKS);
    let wanted = tasks_with(
        &current,
        &[copy(&current, TASKS, 3, 40, &[("task_id", "T3")])],
    );
    let written = write(&adapter, &workspace.root(), TASKS, &Ids(vec![]), |_| {
        wanted.clone()
    })
    .expect("the write succeeds");
    let resolved = with(
        &wanted,
        &[
            (field(TASKS, 40, "task_id"), text("T4")),
            (field(TASKS, 50, "task_id"), text("T5")),
            (field(TASKS, 2, "see_also"), text("T5")),
        ],
    );
    assert_eq!(written, resolved);

    let holder = Workspace::new();
    holder.write(TASKS, &plus_copies(&held, &[(3, 40, "T3", "T3")]));
    let received = write(&holder.tasks(), &holder.root(), TASKS, &Ids(vec![]), |_| {
        resolved.clone()
    })
    .expect("the write succeeds");
    assert_eq!(received, resolved);
}

/// M6.7d review (c): an occurrence arriving at one the file already holds
/// twice folds all three into the lowest UUID, the completion winning.
#[test]
fn an_occurrence_arriving_at_a_held_duplicate_folds_the_whole_group() {
    let workspace = Workspace::new();
    workspace.write(HABITS_CSV, &plus_copies(HABITS, &[(21, 30, "H1", "H3")]));
    let adapter = workspace.habits();
    let written = write(
        &adapter,
        &workspace.root(),
        HABITS_CSV,
        &Ids(vec![]),
        |current| {
            tasks_with(
                current,
                &[copy(
                    current,
                    HABITS_CSV,
                    21,
                    31,
                    &[
                        ("task_id", "H4"),
                        ("status", "done"),
                        ("completed_date", "2026-04-10"),
                        ("last_touched", "2026-04-10"),
                    ],
                )],
            )
        },
    )
    .expect("the write succeeds");
    assert_eq!(rows(&written), 2, "rows 21 and 22 remain");
    assert!(written.contains_key(&row(HABITS_CSV, 21)));
    assert!(written.contains_key(&row(HABITS_CSV, 22)));
    assert_eq!(cell(&written, &field(HABITS_CSV, 21, "status")), "done");
    assert_eq!(
        cell(&written, &field(HABITS_CSV, 21, "completed_date")),
        "2026-04-10"
    );
    assert_eq!(read(&adapter, &workspace.root(), HABITS_CSV), written);
}

/// M6.7d review (d): two Macs that each gave a new task the same next
/// display ID resolve the collision alike when the other's row arrives.
/// Each one's resolution then reaches the other as nothing to change, and a
/// Mac that receives a resolution before resolving adopts it as it is, so
/// no edit travels back.
#[test]
fn two_macs_resolving_one_collision_converge() {
    let stores = [
        plus_copies(TASKS_PLAIN, &[(3, 60, "T3", "T4")]),
        plus_copies(TASKS_PLAIN, &[(3, 40, "T3", "T4")]),
    ];
    let macs = [Workspace::new(), Workspace::new()];
    for (mac, store) in macs.iter().zip(&stores) {
        mac.write(TASKS, store);
    }
    let resolve = |mac: &Workspace, theirs: &Cells| {
        write(&mac.tasks(), &mac.root(), TASKS, &Ids(vec![]), |current| {
            tasks_with(current, std::slice::from_ref(theirs))
        })
        .expect("the write succeeds")
    };
    let first = resolve(&macs[0], &cells_of(TASKS, &stores[1]));
    let second = resolve(&macs[1], &cells_of(TASKS, &stores[0]));
    assert_eq!(first, second, "both Macs resolve the collision alike");
    assert_eq!(cell(&first, &field(TASKS, 40, "task_id")), "T4");
    assert_eq!(cell(&first, &field(TASKS, 60, "task_id")), "T5");

    for (mac, theirs) in [(&macs[0], &second), (&macs[1], &first)] {
        let before = mac.read(TASKS);
        assert_eq!(&resolve(mac, theirs), theirs);
        assert_eq!(mac.read(TASKS), before, "nothing changes");
    }

    let late = Workspace::new();
    late.write(TASKS, &stores[0]);
    let adopted = write(&late.tasks(), &late.root(), TASKS, &Ids(vec![]), |_| {
        second.clone()
    })
    .expect("the write succeeds");
    assert_eq!(adopted, second);
}
