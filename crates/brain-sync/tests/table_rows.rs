//! Rows of documents (plan unit M3.2, contract 5.3 "Rows" and
//! "Conflicts"): row tombstones, the row rule, the delete guard counting
//! rows, and restoring or dismissing conflicts on cells. Two replicas with a
//! `LineTable` on `data/table.txt`, on the in-memory remote. Tests wait for
//! conditions, never for time.

mod support;

use brain_sync::ledger::PendingKind;
use brain_sync::testing::MemoryRemote;
use brain_sync::{Conflict, Value, Work};
use support::replica::{Replica, T0};
use support::tables::{
    TABLE, base, candidates, field, fields, new_revisions, plain, revisions, row, rows, table, text,
};

fn sync_both(a: &mut Replica, b: &mut Replica) {
    for _ in 0..2 {
        a.sync();
        b.sync();
    }
}

fn shared(remote: &MemoryRemote) -> (Replica, Replica) {
    let mut a = plain(remote, "hw-a");
    let mut b = plain(remote, "hw-b");
    a.write(TABLE, &base(), T0);
    a.sync();
    b.sync();
    (a, b)
}

/// [`base`] without `r1`.
fn without_r1() -> String {
    table(&[("r2", "", ""), ("r2", "name", "beta")])
}

/// [`base`] with `r1`'s code replaced.
fn with_code(code: &str) -> String {
    table(&[
        ("r1", "", ""),
        ("r1", "code", code),
        ("r1", "name", "alpha"),
        ("r2", "", ""),
        ("r2", "name", "beta"),
    ])
}

fn conflicts(replica: &Replica) -> Vec<Conflict> {
    replica.engine.conflicts().expect("list the conflicts")
}

#[test]
fn a_deleted_row_emits_one_tombstone() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = shared(&remote);
    let before = revisions(&remote);
    a.write(TABLE, &without_r1(), T0 + 1_000);
    a.sync();
    let new = new_revisions(&remote, &before);
    assert_eq!(new.len(), 1, "{new:?}");
    let mutations = &new[0].mutations;
    assert_eq!(mutations.len(), 1, "{mutations:?}");
    assert_eq!(mutations[0].target, row("r1"));
    assert_eq!(mutations[0].value, Value::Deleted);
    b.sync();
    assert_eq!(b.read(TABLE), Some(without_r1()));
}

/// A deletes `r1` at `delete_at`, B edits `r1.code` at `edit_at`, without
/// seeing each other.
fn delete_against_edit(remote: &MemoryRemote, delete_at: i64, edit_at: i64) -> (Replica, Replica) {
    let (mut a, mut b) = shared(remote);
    a.clock.set(delete_at);
    a.write(TABLE, &without_r1(), delete_at);
    b.write(TABLE, &with_code("edited"), edit_at);
    sync_both(&mut a, &mut b);
    (a, b)
}

#[test]
fn a_row_delete_against_a_newer_field_edit_keeps_the_row() {
    let remote = MemoryRemote::new();
    let (a, b) = delete_against_edit(&remote, T0 + 1_000, T0 + 2_000);
    assert_eq!(b.read(TABLE), Some(with_code("edited")));
    // A wrote the row back: same cells, the row's lines appended.
    assert_eq!(fields(&a), fields(&b));
    assert_eq!(rows(&a), rows(&b));
    // The delete lost, like a file's delete against a newer edit: listed
    // as a loser, with what the row rule shows as the winner.
    let listed = conflicts(&a);
    assert_eq!(listed, conflicts(&b), "the same conflict on both replicas");
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].target, row("r1"));
    assert_eq!(listed[0].winner.value, Value::Present);
    let losers: Vec<&Value> = listed[0].losers.iter().map(|loser| &loser.value).collect();
    assert_eq!(losers, [&Value::Deleted]);
}

#[test]
fn restoring_a_row_delete_that_lost_removes_the_row_everywhere() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = delete_against_edit(&remote, T0 + 1_000, T0 + 2_000);
    let listed = conflicts(&b);
    assert_eq!(listed.len(), 1, "{listed:?}");
    b.engine
        .restore(&row("r1"), &listed[0].losers[0].rev)
        .expect("restore the delete");
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(replica.read(TABLE), Some(without_r1()));
        assert!(conflicts(replica).is_empty(), "{:?}", conflicts(replica));
    }
}

/// B deletes `r1`, adds it back and edits its code at `T0 + 3_000`; A
/// deletes it at `T0 + 2_000`, unseen by B. The newer field edit keeps the
/// row visible although its `Row` winner is A's deletion.
#[test]
fn dismissing_the_conflict_of_a_row_a_newer_edit_keeps_leaves_it_visible() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = shared(&remote);
    b.write(TABLE, &without_r1(), T0 + 1_000);
    b.sync();
    b.write(TABLE, &base(), T0 + 1_500);
    b.sync();
    b.write(TABLE, &with_code("late"), T0 + 3_000);
    b.sync();
    a.write(TABLE, &without_r1(), T0 + 2_000);
    a.sync();
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(fields(replica), fields(&b));
        assert_eq!(rows(replica).len(), 2, "{:?}", replica.read(TABLE));
    }
    let listed = conflicts(&a);
    assert_eq!(listed, conflicts(&b));
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].target, row("r1"));
    assert_eq!(
        listed[0].winner.value,
        Value::Present,
        "the shown value wins"
    );
    assert!(
        listed[0]
            .losers
            .iter()
            .all(|loser| loser.value == Value::Deleted)
    );
    a.engine
        .dismiss(&row("r1"))
        .expect("dismiss the row conflict");
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(rows(replica).len(), 2, "kept: {:?}", replica.read(TABLE));
        assert_eq!(
            fields(replica).get(&("r1".to_owned(), "code".to_owned())),
            Some(&"late".to_owned())
        );
        assert!(conflicts(replica).is_empty(), "{:?}", conflicts(replica));
    }
}

#[test]
fn a_row_delete_newer_than_every_field_edit_removes_the_row() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = delete_against_edit(&remote, T0 + 2_000, T0 + 1_000);
    assert_eq!(a.read(TABLE), Some(without_r1()));
    assert_eq!(b.read(TABLE), Some(without_r1()));

    let listed = conflicts(&a);
    assert_eq!(listed, conflicts(&b), "the same conflict on both replicas");
    assert_eq!(listed.len(), 1, "{listed:?}");
    let conflict = &listed[0];
    assert_eq!(conflict.target, row("r1"));
    assert_eq!(conflict.winner.value, Value::Deleted);
    assert_eq!(conflict.losers.len(), 1);
    assert_eq!(conflict.losers[0].value, Value::Present);

    a.engine
        .restore(&conflict.target, &conflict.losers[0].rev)
        .expect("restore the row");
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(rows(replica).len(), 2, "{:?}", replica.read(TABLE));
        assert_eq!(
            fields(replica).get(&("r1".to_owned(), "code".to_owned())),
            Some(&"edited".to_owned())
        );
        assert_eq!(
            fields(replica).get(&("r1".to_owned(), "name".to_owned())),
            Some(&"alpha".to_owned())
        );
        assert_eq!(conflicts(replica).len(), 0);
    }
}

#[test]
fn dismissing_a_row_conflict_keeps_the_row_deleted_everywhere() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = delete_against_edit(&remote, T0 + 2_000, T0 + 1_000);
    assert_eq!(conflicts(&b).len(), 1);
    b.engine
        .dismiss(&row("r1"))
        .expect("dismiss the row conflict");
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(replica.read(TABLE), Some(without_r1()));
        assert!(conflicts(replica).is_empty(), "{:?}", conflicts(replica));
    }
}

#[test]
fn a_revived_row_can_be_deleted_again() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = delete_against_edit(&remote, T0 + 1_000, T0 + 2_000);
    assert_eq!(rows(&a).len(), 2, "revived: {:?}", a.read(TABLE));
    a.clock.set(T0 + 10_000);
    let kept: String = a
        .read(TABLE)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("r1\t"))
        .flat_map(|line| [line, "\n"])
        .collect();
    a.write(TABLE, &kept, T0 + 10_000);
    sync_both(&mut a, &mut b);
    assert_eq!(
        a.read(TABLE),
        Some(without_r1()),
        "A's second delete stands"
    );
    assert_eq!(b.read(TABLE), Some(without_r1()));
}

#[test]
fn a_row_deleted_after_its_edit_was_seen_is_no_conflict() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = shared(&remote);
    b.write(TABLE, &with_code("edited"), T0 + 1_000);
    sync_both(&mut a, &mut b);
    a.clock.set(T0 + 500);
    a.write(TABLE, &without_r1(), T0 + 2_000);
    sync_both(&mut a, &mut b);
    assert_eq!(b.read(TABLE), Some(without_r1()), "the delete saw the edit");
    assert!(conflicts(&a).is_empty(), "{:?}", conflicts(&a));
}

#[test]
fn deleting_most_rows_is_held_by_the_delete_guard() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    let mut b = plain(&remote, "hw-b");
    let all: Vec<String> = (0..30).map(|n| format!("r{n:02}")).collect();
    let lines = |names: &[String]| -> String {
        let cells: Vec<(&str, &str, &str)> = names
            .iter()
            .flat_map(|name| [(name.as_str(), "", ""), (name.as_str(), "name", "n")])
            .collect();
        table(&cells)
    };
    a.write(TABLE, &lines(&all), T0);
    a.sync();
    b.sync();
    let before = revisions(&remote);
    a.write(TABLE, &lines(&all[..10]), T0 + 1_000);
    a.sync();
    b.sync();
    assert!(
        new_revisions(&remote, &before).is_empty(),
        "nothing published"
    );
    let held: Vec<(String, PendingKind)> = a
        .engine
        .pending()
        .expect("pending")
        .into_iter()
        .map(|row| (row.path, row.kind))
        .collect();
    assert_eq!(held, [(".".to_owned(), PendingKind::DeleteGuard)]);
    assert_eq!(rows(&b).len(), 30);

    a.engine
        .run_until_settled(
            &Work {
                confirm_deletes: true,
                ..Work::all()
            },
            support::replica::LIVENESS,
        )
        .expect("a confirmed sync settles");
    b.sync();
    assert_eq!(rows(&b).len(), 10);
}

#[test]
fn a_table_write_never_records_tombstones_the_guard_holds() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    let mut b = plain(&remote, "hw-b");
    let all: Vec<String> = (0..30).map(|n| format!("r{n:02}")).collect();
    let lines = |names: &[String], first: &str| -> String {
        let cells: Vec<(&str, &str, &str)> = names
            .iter()
            .flat_map(|name| {
                let value = if name == "r00" { first } else { "n" };
                [(name.as_str(), "", ""), (name.as_str(), "name", value)]
            })
            .collect();
        table(&cells)
    };
    a.write(TABLE, &lines(&all, "n"), T0);
    a.sync();
    b.sync();
    // A holds 20 row deletions; B edits a row A kept.
    a.write(TABLE, &lines(&all[..10], "n"), T0 + 1_000);
    a.sync();
    b.write(TABLE, &lines(&all, "from b"), T0 + 2_000);
    b.sync();
    let before = revisions(&remote);
    a.sync();
    b.sync();
    assert_eq!(
        a.read(TABLE),
        Some(lines(&all[..10], "n")),
        "A's file waits"
    );
    assert_eq!(rows(&b).len(), 30, "no deletion reached B");
    assert_eq!(new_revisions(&remote, &before).len(), 0);
}

/// A writes `older` and B writes `newer` into `r1.code`, unseen by each
/// other.
fn code_conflict(remote: &MemoryRemote) -> (Replica, Replica) {
    let (mut a, mut b) = shared(remote);
    a.write(TABLE, &with_code("older"), T0 + 1_000);
    b.write(TABLE, &with_code("newer"), T0 + 2_000);
    sync_both(&mut a, &mut b);
    (a, b)
}

#[test]
fn restore_and_dismiss_work_on_cells() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = code_conflict(&remote);
    let listed = conflicts(&a);
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].target, field("r1", "code"));
    a.engine
        .restore(&listed[0].target, &listed[0].losers[0].rev)
        .expect("restore the loser");
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(replica.read(TABLE), Some(with_code("older")));
        assert_eq!(conflicts(replica).len(), 0);
    }

    let remote = MemoryRemote::new();
    let (mut a, mut b) = code_conflict(&remote);
    b.engine
        .dismiss(&field("r1", "code"))
        .expect("dismiss the conflict");
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(replica.read(TABLE), Some(with_code("newer")));
        assert_eq!(conflicts(replica).len(), 0);
        assert_eq!(
            candidates(replica, &field("r1", "code"))[0].value,
            text("newer")
        );
    }
}

/// A field conflict left in a row that a replica then deleted, having seen
/// both values, is not listed: the row is not shown, so restoring or
/// dismissing it would bring the row back on every replica.
#[test]
fn a_field_conflict_in_a_deleted_row_is_not_listed_and_never_revives_it() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = code_conflict(&remote);
    a.write(TABLE, &without_r1(), T0 + 3_000);
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(replica.read(TABLE), Some(without_r1()));
        assert!(conflicts(replica).is_empty(), "{:?}", conflicts(replica));
    }
    let older = candidates(&a, &field("r1", "code"))
        .into_iter()
        .find(|candidate| candidate.value == text("older"))
        .expect("the losing edit is still a candidate");
    b.engine
        .dismiss(&field("r1", "code"))
        .expect("dismissing records nothing");
    a.engine
        .restore(&field("r1", "code"), &older.rev)
        .expect("restoring records nothing");
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(replica.read(TABLE), Some(without_r1()), "still deleted");
        assert!(conflicts(replica).is_empty(), "{:?}", conflicts(replica));
    }
}
