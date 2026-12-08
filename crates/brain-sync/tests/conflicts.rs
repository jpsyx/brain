//! Conflicts on files: list, restore and dismiss (plan unit M3.1, contract
//! 5.3, design D2 and 4.2), on the in-memory remote with clocks and mtimes
//! set explicitly. Tests wait for conditions, never for time.

mod support;

use brain_sync::testing::{MemoryRemote, file};
use brain_sync::{Candidate, Conflict, ConflictChanged, Digest, RevisionId, Seen, Value, layout};
use sha2::{Digest as _, Sha256};
use support::recording::{GetLog, Recording};
use support::replica::{NOW_MS, Replica, T0, workspace};

fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::new(Box::new(remote.clone()), workspace(1), hardware)
}

fn blob(content: &str) -> Value {
    Value::Blob {
        sha256: Digest(Sha256::digest(content.as_bytes()).into()),
        len: content.len() as u64,
    }
}

fn object_key(content: &str) -> String {
    layout::object(&Digest(Sha256::digest(content.as_bytes()).into()))
}

fn conflicts(replica: &Replica) -> Vec<Conflict> {
    replica.engine.conflicts().expect("list the conflicts")
}

fn candidates(replica: &Replica, path: &str) -> Vec<Candidate> {
    replica
        .engine
        .ledger()
        .candidates(&file(path))
        .expect("read the candidates")
}

fn sync_both(a: &mut Replica, b: &mut Replica) {
    for _ in 0..2 {
        a.sync();
        b.sync();
    }
}

/// A and B share `a.md` = "common", then A writes `a_text` at `a_at` and B
/// writes `b_text` at `b_at` without seeing each other. `None` deletes.
fn diverge(
    remote: &MemoryRemote,
    b_remote: Box<dyn brain_sync::Remote>,
    a_edit: (Option<&str>, i64),
    b_edit: (Option<&str>, i64),
) -> (Replica, Replica) {
    let mut a = replica(remote, "hw-a");
    let mut b = Replica::new(b_remote, workspace(1), "hw-b");
    a.write("a.md", "common\n", T0);
    a.sync();
    b.sync();
    for (replica, (text, at)) in [(&mut a, a_edit), (&mut b, b_edit)] {
        if let Some(text) = text {
            replica.write("a.md", text, at);
        } else {
            replica.clock.set(at);
            replica.delete("a.md");
        }
    }
    sync_both(&mut a, &mut b);
    (a, b)
}

/// A writes "from a" at T0 + 1 s, B writes "from b" at T0 + 2 s.
fn concurrent(remote: &MemoryRemote) -> (Replica, Replica) {
    diverge(
        remote,
        Box::new(remote.clone()),
        (Some("from a\n"), T0 + 1_000),
        (Some("from b\n"), T0 + 2_000),
    )
}

/// The one conflict both replicas list, checked to be the same on both.
fn the_conflict(a: &Replica, b: &Replica) -> Conflict {
    let listed = conflicts(a);
    assert_eq!(listed.len(), 1, "one conflict on A: {listed:?}");
    assert_eq!(listed, conflicts(b), "the same conflict on both replicas");
    listed.into_iter().next().expect("one conflict")
}

#[test]
fn concurrent_edits_list_one_conflict_with_the_older_as_loser() {
    let remote = MemoryRemote::new();
    let (a, b) = concurrent(&remote);
    let conflict = the_conflict(&a, &b);
    assert_eq!(conflict.target, file("a.md"));
    assert_eq!(conflict.winner.value, blob("from b\n"));
    assert_eq!(conflict.winner.at, T0 + 2_000);
    assert_eq!(conflict.losers.len(), 1);
    assert_eq!(conflict.losers[0].value, blob("from a\n"));
    assert_eq!(conflict.losers[0].at, T0 + 1_000);
}

#[test]
fn losers_are_listed_newest_first() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    let mut c = replica(&remote, "hw-c");
    a.write("a.md", "common\n", T0);
    a.sync();
    b.sync();
    c.sync();
    a.write("a.md", "from a\n", T0 + 1_000);
    b.write("a.md", "from b\n", T0 + 3_000);
    c.write("a.md", "from c\n", T0 + 2_000);
    for _ in 0..2 {
        a.sync();
        b.sync();
        c.sync();
    }
    let listed = conflicts(&a);
    assert_eq!(listed.len(), 1);
    let ats: Vec<i64> = listed[0].losers.iter().map(|loser| loser.at).collect();
    assert_eq!(ats, [T0 + 2_000, T0 + 1_000]);
    assert_eq!(listed, conflicts(&c));
}

#[test]
fn restoring_a_loser_makes_it_current_everywhere() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = concurrent(&remote);
    let conflict = the_conflict(&a, &b);
    let now = NOW_MS + 60_000;
    b.clock.set(now);
    b.engine
        .restore(&conflict.target, &conflict.losers[0].rev)
        .expect("restore the loser");
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md").as_deref(), Some("from a\n"));
        assert_eq!(conflicts(replica).len(), 0);
        let current = candidates(replica, "a.md");
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].value, blob("from a\n"));
        assert_eq!(current[0].at, now);
    }
    assert_eq!(a.tree(), b.tree());
}

#[test]
fn restoring_fetches_the_losers_blob_lazily() {
    let remote = MemoryRemote::new();
    let (recording, gets): (Recording, GetLog) = Recording::new(Box::new(remote.clone()));
    let (mut a, mut b) = diverge(
        &remote,
        Box::new(recording),
        (Some("from a\n"), T0 + 1_000),
        (Some("from b\n"), T0 + 2_000),
    );
    let loser = object_key("from a\n");
    assert_eq!(gets.under(&loser), 0, "the loser is not fetched before");
    let conflict = the_conflict(&a, &b);
    b.engine
        .restore(&conflict.target, &conflict.losers[0].rev)
        .expect("restore the loser");
    sync_both(&mut a, &mut b);
    assert_eq!(gets.under(&loser), 1, "the loser is fetched once restored");
    assert_eq!(b.read("a.md").as_deref(), Some("from a\n"));
}

#[test]
fn dismissing_keeps_the_winner_and_closes_the_conflict_everywhere() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = concurrent(&remote);
    let conflict = the_conflict(&a, &b);
    a.engine.dismiss(&conflict.target).expect("dismiss");
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md").as_deref(), Some("from b\n"));
        assert_eq!(conflicts(replica).len(), 0);
        let current = candidates(replica, "a.md");
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].value, blob("from b\n"));
        assert_eq!(current[0].replica, a.engine.ledger().replica());
    }
}

#[test]
fn restore_refuses_a_revision_that_is_not_a_candidate() {
    let remote = MemoryRemote::new();
    let (mut a, b) = concurrent(&remote);
    let conflict = the_conflict(&a, &b);
    let outbox = a.engine.ledger().outbox().expect("the outbox").len();
    let stranger = RevisionId(Digest([7; 32]));
    assert!(a.engine.restore(&conflict.target, &stranger).is_err());
    // A revision the candidates observed is history, not a candidate.
    let history = a
        .engine
        .ledger()
        .revision(conflict.losers[0].rev)
        .expect("read the loser")
        .expect("the loser is known");
    let observed = *history.mutations[0]
        .observed
        .first()
        .expect("the loser observed the common version");
    assert!(a.engine.restore(&conflict.target, &observed).is_err());
    assert!(
        a.engine
            .restore(&file("other.md"), &conflict.losers[0].rev)
            .is_err()
    );
    assert_eq!(
        a.engine.ledger().outbox().expect("the outbox").len(),
        outbox
    );
    assert_eq!(conflicts(&a), [conflict]);
}

#[test]
fn a_delete_against_a_newer_edit_keeps_the_file() {
    let remote = MemoryRemote::new();
    let (a, b) = diverge(
        &remote,
        Box::new(remote.clone()),
        (None, T0 + 1_000),
        (Some("from b\n"), T0 + 2_000),
    );
    let conflict = the_conflict(&a, &b);
    assert_eq!(conflict.winner.value, blob("from b\n"));
    assert_eq!(conflict.losers.len(), 1);
    assert_eq!(conflict.losers[0].value, Value::Deleted);
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md").as_deref(), Some("from b\n"));
    }
}

#[test]
fn a_delete_newer_than_an_edit_removes_the_file_and_the_edit_is_restorable() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = diverge(
        &remote,
        Box::new(remote.clone()),
        (Some("from a\n"), T0 + 1_000),
        (None, T0 + 2_000),
    );
    let conflict = the_conflict(&a, &b);
    assert_eq!(conflict.winner.value, Value::Deleted);
    assert_eq!(conflict.losers[0].value, blob("from a\n"));
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md"), None);
    }
    b.engine
        .restore(&conflict.target, &conflict.losers[0].rev)
        .expect("restore the edit");
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md").as_deref(), Some("from a\n"));
        assert_eq!(conflicts(replica).len(), 0);
    }
}

#[test]
fn clock_skew_cannot_make_an_edit_lose_to_what_it_observed() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    let ahead = NOW_MS + 3_600_000;
    a.clock.set(ahead);
    a.write("a.md", "v1\n", ahead);
    a.sync();
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("v1\n"));
    let v1 = candidates(&b, "a.md");
    assert_eq!(v1.len(), 1);
    assert_eq!(v1[0].at, ahead);
    b.write("a.md", "v2\n", NOW_MS - 1_000);
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        let current = candidates(replica, "a.md");
        assert_eq!(current.len(), 1, "B's edit is the only candidate");
        assert_eq!(current[0].value, blob("v2\n"));
        assert_eq!(current[0].at, ahead + 1);
        assert_eq!(replica.read("a.md").as_deref(), Some("v2\n"));
        assert_eq!(conflicts(replica).len(), 0);
    }
}

#[test]
fn equal_content_from_two_replicas_is_not_a_conflict() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    a.sync();
    b.sync();
    a.write("a.md", "same\n", T0 + 1_000);
    b.write("a.md", "same\n", T0 + 2_000);
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(candidates(replica, "a.md").len(), 2);
        assert_eq!(conflicts(replica).len(), 0);
    }
}

#[test]
fn dismissing_or_restoring_without_a_conflict_records_nothing() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "only\n", T0);
    a.sync();
    let only = candidates(&a, "a.md")[0].rev;
    a.engine.dismiss(&file("a.md")).expect("dismiss nothing");
    a.engine
        .restore(&file("a.md"), &only)
        .expect("restore the only one");
    assert_eq!(a.engine.ledger().outbox().expect("the outbox").len(), 0);
    assert_eq!(candidates(&a, "a.md")[0].rev, only);
}

#[test]
fn a_client_lists_the_conflicts_read_only_without_an_engine() {
    let remote = MemoryRemote::new();
    let (_a, b) = concurrent(&remote);

    let listed = brain_sync::client::conflicts(&b.dir.path().join("state")).expect("listed");

    assert_eq!(listed.replica, Some(b.engine.ledger().replica()));
    assert_eq!(listed.conflicts, conflicts(&b));
    let empty = tempfile::tempdir().expect("a directory");
    let none = brain_sync::client::conflicts(empty.path()).expect("listed");
    assert_eq!(none.conflicts.len(), 0);
    assert_eq!(none.replica, None);
    assert_eq!(
        std::fs::read_dir(empty.path())
            .expect("the directory")
            .count(),
        0,
        "listing created a file"
    );
}

/// A choice names the winner its reviewer saw (M5 review). When another
/// version became current since, or the conflict closed, the choice is
/// refused and records nothing.
#[test]
fn a_choice_made_against_a_stale_winner_is_refused() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = concurrent(&remote);
    let seen = the_conflict(&a, &b);
    b.write("a.md", "from b again\n", T0 + 3_000);
    sync_both(&mut a, &mut b);
    let current = the_conflict(&a, &b);
    assert_ne!(current.winner.rev, seen.winner.rev);
    let outbox = a.engine.ledger().outbox().expect("the outbox").len();

    let restore = a
        .engine
        .restore_seen(&seen.target, &seen.losers[0].rev, &winner_only(&seen))
        .expect_err("a stale restore is refused");
    let dismiss = a
        .engine
        .dismiss_seen(&seen.target, &winner_only(&seen))
        .expect_err("a stale dismiss is refused");

    for error in [restore, dismiss] {
        assert!(
            format!("{error:#}").contains("changed since it was reviewed"),
            "{error:#}"
        );
    }
    assert_eq!(
        a.engine.ledger().outbox().expect("the outbox").len(),
        outbox
    );
    a.engine
        .dismiss_seen(&current.target, &winner_only(&current))
        .expect("the current winner is kept");
    let gone = a
        .engine
        .dismiss_seen(&current.target, &winner_only(&current))
        .expect_err("a closed conflict is refused");
    assert!(
        format!("{gone:#}").contains("no longer in conflict"),
        "{gone:#}"
    );
}

/// What a reviewer who looked only at the winner saw.
fn winner_only(conflict: &Conflict) -> Seen {
    Seen {
        winner: Some(conflict.winner.rev),
        ..Seen::default()
    }
}

/// Everything a reviewer saw of `conflict`: its winner and every loser.
fn reviewed(conflict: &Conflict) -> Seen {
    Seen {
        winner: Some(conflict.winner.rev),
        losers: Some(conflict.losers.iter().map(|loser| loser.rev).collect()),
        field_candidates: Some(conflict.field_candidates.clone()),
    }
}

/// A choice names every version its reviewer saw (M7.6). A version that
/// arrived since, even one that lost to the same winner, refuses the choice:
/// recorded, the choice would observe it, and it would drop out of the
/// conflict without anyone having seen it.
#[test]
fn a_choice_made_before_a_late_loser_arrived_is_refused_and_keeps_it() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    let mut c = replica(&remote, "hw-c");
    a.write("a.md", "common\n", T0);
    a.sync();
    b.sync();
    c.sync();
    a.write("a.md", "from a\n", T0 + 1_000);
    b.write("a.md", "from b\n", T0 + 3_000);
    sync_both(&mut a, &mut b);
    let seen = the_conflict(&a, &b);
    assert_eq!(seen.losers.len(), 1);

    c.write("a.md", "from c\n", T0 + 2_000);
    c.sync();
    sync_both(&mut a, &mut b);
    let current = the_conflict(&a, &b);
    assert_eq!(current.winner.rev, seen.winner.rev, "the same winner");
    assert_eq!(current.losers.len(), 2, "c's version arrived: {current:?}");
    let late = current.losers[0].rev;
    let outbox = a.engine.ledger().outbox().expect("the outbox").len();

    let restore = a
        .engine
        .restore_seen(&seen.target, &seen.losers[0].rev, &reviewed(&seen))
        .expect_err("a restore made before the late loser is refused");
    let dismiss = a
        .engine
        .dismiss_seen(&seen.target, &reviewed(&seen))
        .expect_err("a dismiss made before the late loser is refused");

    for error in [restore, dismiss] {
        let refused = error
            .downcast_ref::<ConflictChanged>()
            .unwrap_or_else(|| panic!("a typed refusal: {error:#}"));
        assert!(
            matches!(refused, ConflictChanged::Losers { added, gone, .. } if added == &[late] && gone.is_empty()),
            "{refused:?}"
        );
        let text = format!("{error:#}");
        assert!(text.contains("changed since it was reviewed"), "{text}");
        assert!(text.contains("review it again"), "{text}");
    }
    assert_eq!(
        a.engine.ledger().outbox().expect("the outbox").len(),
        outbox,
        "a refusal records nothing"
    );
    assert_eq!(
        the_conflict(&a, &b),
        current,
        "the late loser is still listed"
    );

    a.engine
        .dismiss_seen(&current.target, &reviewed(&current))
        .expect("a choice made against every current version is served");
}
