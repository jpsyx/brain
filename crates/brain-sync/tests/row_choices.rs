//! Choices on row conflicts made against a reviewed conflict (M7.6 review).
//! A choice on a `Row` observes every candidate of the row's fields, so it
//! names the field versions it was made against too: a field edit that
//! arrived after the review refuses the choice instead of being observed
//! and vanishing with the row. Three replicas with a `LineTable` on
//! `data/table.txt`, on the in-memory remote. Tests wait for conditions,
//! never for time.

mod support;

use brain_sync::testing::MemoryRemote;
use brain_sync::{Conflict, ConflictChanged, RevisionId, Seen, Value};
use support::replica::{Replica, T0};
use support::tables::{TABLE, base, fields, plain, table};

/// [`base`] with `r1`'s fields set.
fn with_r1(code: &str, name: &str) -> String {
    table(&[
        ("r1", "", ""),
        ("r1", "code", code),
        ("r1", "name", name),
        ("r2", "", ""),
        ("r2", "name", "beta"),
    ])
}

/// [`base`] without `r1`.
fn without_r1() -> String {
    table(&[("r2", "", ""), ("r2", "name", "beta")])
}

/// Writes `content` at `at`, with the replica's clock there too.
fn edit(replica: &mut Replica, content: &str, at: i64) {
    replica.clock.set(at);
    replica.write(TABLE, content, at);
    replica.sync();
}

/// A, B and C, sharing [`base`].
fn three(remote: &MemoryRemote) -> (Replica, Replica, Replica) {
    let mut a = plain(remote, "hw-a");
    let mut b = plain(remote, "hw-b");
    let mut c = plain(remote, "hw-c");
    a.write(TABLE, &base(), T0);
    for replica in [&mut a, &mut b, &mut c] {
        replica.sync();
    }
    (a, b, c)
}

fn sync_both(a: &mut Replica, b: &mut Replica) {
    for _ in 0..2 {
        a.sync();
        b.sync();
    }
}

fn the_conflict(replica: &Replica) -> Conflict {
    let listed = replica.engine.conflicts().expect("list the conflicts");
    assert_eq!(listed.len(), 1, "{listed:?}");
    listed.into_iter().next().expect("one conflict")
}

/// Everything a reviewer saw of `conflict`.
fn reviewed(conflict: &Conflict) -> Seen {
    Seen {
        winner: Some(conflict.winner.rev),
        losers: Some(conflict.losers.iter().map(|loser| loser.rev).collect()),
        field_candidates: Some(conflict.field_candidates.clone()),
    }
}

fn deletion(conflict: &Conflict) -> RevisionId {
    conflict
        .losers
        .iter()
        .find(|loser| loser.value == Value::Deleted)
        .expect("a deletion lost")
        .rev
}

/// A reviews its row conflict, then C, which has seen none of it, edits
/// `r1.name` at `at` and publishes. The row's own versions stay the same,
/// yet a restore of the deletion made against the review is refused,
/// records nothing, and C's edit stays on A.
fn a_late_field_edit_refuses_the_restore(mut a: Replica, mut b: Replica, mut c: Replica, at: i64) {
    let seen = the_conflict(&a);

    edit(&mut c, &with_r1("x", "gamma"), at);
    sync_both(&mut a, &mut b);
    let current = the_conflict(&a);
    assert_eq!(current.winner, seen.winner, "the same winner");
    assert_eq!(current.losers, seen.losers, "the same losers");
    assert_ne!(current.field_candidates, seen.field_candidates);
    let outbox = a.engine.ledger().outbox().expect("the outbox").len();

    let error = a
        .engine
        .restore_seen(&seen.target, &deletion(&seen), &reviewed(&seen))
        .expect_err("a restore made before the field edit is refused");

    let refused = error
        .downcast_ref::<ConflictChanged>()
        .unwrap_or_else(|| panic!("a typed refusal: {error:#}"));
    assert!(
        matches!(refused, ConflictChanged::Fields { added, .. } if added.len() == 1),
        "{refused:?}"
    );
    assert!(
        format!("{error:#}").contains("review it again"),
        "{error:#}"
    );
    assert_eq!(
        a.engine.ledger().outbox().expect("the outbox").len(),
        outbox,
        "a refusal records nothing"
    );
    assert_eq!(
        fields(&a).get(&("r1".to_owned(), "name".to_owned())),
        Some(&"gamma".to_owned()),
        "C's edit stays"
    );
    a.engine
        .restore_seen(&current.target, &deletion(&current), &reviewed(&current))
        .expect("a restore made against the current fields is served");
}

/// The row's `Row` winner is a newer re-add, its loser A's deletion.
#[test]
fn a_late_field_edit_refuses_restoring_a_row_deletion() {
    let remote = MemoryRemote::new();
    let (mut a, mut b, c) = three(&remote);
    edit(&mut b, &without_r1(), T0 + 1_000);
    edit(&mut b, &base(), T0 + 3_000);
    edit(&mut a, &without_r1(), T0 + 2_000);
    sync_both(&mut a, &mut b);
    let seen = the_conflict(&a);
    assert_eq!(seen.winner.value, Value::Present);
    assert_eq!(seen.losers.len(), 1, "{seen:?}");

    a_late_field_edit_refuses_the_restore(a, b, c, T0 + 2_500);
}

/// The row's `Row` winner is A's deletion, kept visible by B's newer field
/// edit: the listed winner is that edit. C's older edit leaves it the
/// winner.
#[test]
fn a_late_field_edit_refuses_restoring_a_deletion_a_newer_edit_kept_visible() {
    let remote = MemoryRemote::new();
    let (mut a, mut b, c) = three(&remote);
    edit(&mut a, &without_r1(), T0 + 1_000);
    edit(&mut b, &with_r1("edited", "alpha"), T0 + 2_000);
    sync_both(&mut a, &mut b);
    let seen = the_conflict(&a);
    assert_eq!(seen.winner.value, Value::Present, "the field edit keeps it");
    assert_eq!(seen.losers.len(), 1, "{seen:?}");

    a_late_field_edit_refuses_the_restore(a, b, c, T0 + 1_500);
}
