//! Lazy fetch and deferred targets (plan unit M2.6, design 4.5 and 4.11,
//! clarification C11), on the in-memory remote. Tests wait for conditions,
//! never for time.

mod support;

use std::fs;

use brain_sync::ledger::PendingKind;
use brain_sync::testing::MemoryRemote;
use brain_sync::{Digest, Work, layout};
use sha2::{Digest as _, Sha256};
use support::forge::Forge;
use support::recording::Recording;
use support::replica::{LIVENESS, Replica, T0, upload, wait_until, workspace};

fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::new(Box::new(remote.clone()), workspace(1), hardware)
}

fn object_key(content: &str) -> String {
    layout::object(&Digest(Sha256::digest(content.as_bytes()).into()))
}

fn rows(replica: &Replica) -> Vec<(String, PendingKind)> {
    replica
        .engine
        .pending()
        .expect("the pending rows")
        .into_iter()
        .map(|row| (row.path, row.kind))
        .collect()
}

#[test]
fn a_new_replica_downloads_only_current_winners() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    for (at, text) in [
        (T0, "one\n"),
        (T0 + 1_000, "two\n"),
        (T0 + 2_000, "three\n"),
    ] {
        a.write("a.md", text, at);
        a.sync();
    }

    let (recording, gets) = Recording::new(Box::new(remote));
    let mut b = Replica::new(Box::new(recording), workspace(1), "hw-b");
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("three\n"));
    assert_eq!(gets.under("objects/"), 1, "{:?}", gets.keys());
}

#[test]
fn a_missing_object_defers_only_its_target() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    for name in ["a", "b", "c"] {
        a.write(&format!("{name}.md"), &format!("{name}\n"), T0);
    }
    a.sync();
    remote.remove(&object_key("b\n"));

    let mut b = replica(&remote, "hw-b");
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("a\n"));
    assert_eq!(b.read("c.md").as_deref(), Some("c\n"));
    assert_eq!(b.read("b.md"), None);
    assert_eq!(
        rows(&b),
        vec![("b.md".to_owned(), PendingKind::MissingObject)]
    );

    upload(&remote, &object_key("b\n"), b"b\n");
    b.sync();
    assert_eq!(b.tree(), a.tree());
    assert_eq!(rows(&b), Vec::new());
}

#[test]
fn a_corrupt_download_is_rejected_and_retried() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "intact\n", T0);
    a.sync();

    // One spoiled download: deleted, then fetched again after the backoff.
    remote.corrupt_next_get("objects/");
    let mut b = replica(&remote, "hw-b");
    wait_until(|| {
        b.engine.step(&Work::all()).expect("a step");
        let seen = b.read("a.md");
        assert!(
            seen.is_none() || seen.as_deref() == Some("intact\n"),
            "{seen:?}"
        );
        b.clock.advance(1_000);
        seen.is_some()
    });
    assert_eq!(rows(&b), Vec::new());

    // Three in a row: the target waits for the next discover cycle.
    a.write("a.md", "second\n", T0 + 1_000);
    a.sync();
    for _ in 0..3 {
        remote.corrupt_next_get("objects/");
    }
    wait_until(|| {
        b.engine.step(&Work::all()).expect("a step");
        assert_eq!(b.read("a.md").as_deref(), Some("intact\n"));
        b.clock.advance(1_000);
        rows(&b) == vec![("a.md".to_owned(), PendingKind::MissingObject)]
    });
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("second\n"));
    assert_eq!(rows(&b), Vec::new());
}

#[test]
fn an_unreadable_revision_is_recorded_and_the_stream_continues() {
    let remote = MemoryRemote::new();
    let mut forge = Forge::new(&remote, 7);
    forge.file("a.md", "a\n", T0);
    forge.unknown_target(T0 + 1);
    forge.file("b.md", "b\n", T0 + 2);
    forge.publish();

    let mut b = replica(&remote, "hw-b");
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("a\n"));
    assert_eq!(b.read("b.md").as_deref(), Some("b\n"));
    assert_eq!(
        rows(&b),
        vec![(
            format!("{}:2", forge.stream),
            PendingKind::UnreadableRevision
        )]
    );
    let cursor = b.engine.ledger().cursor(forge.stream).unwrap();
    assert_eq!(cursor.expect("a cursor").seq, 3);
}

#[test]
fn a_corrupt_segment_stops_only_its_stream() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "from a\n", T0);
    a.sync();
    let mut forge = Forge::new(&remote, 7);
    forge.file("c.md", "c\n", T0);
    forge.file("d.md", "d\n", T0 + 1);
    let healthy = forge.clone();
    forge.tamper(2);
    forge.publish();

    let mut b = replica(&remote, "hw-b");
    b.write("mine.md", "mine\n", T0);
    let report = b.sync();
    assert_eq!(report.captured, 1, "first contact completed");
    assert_eq!(b.read("a.md").as_deref(), Some("from a\n"));
    assert_eq!(
        b.read("c.md"),
        None,
        "the segment is applied whole or not at all"
    );
    assert_eq!(
        rows(&b),
        vec![(forge.stream.to_string(), PendingKind::UnreadableRevision)]
    );

    // The stream is read again on every cycle.
    healthy.publish();
    b.sync();
    assert_eq!(b.read("c.md").as_deref(), Some("c\n"));
    assert_eq!(b.read("d.md").as_deref(), Some("d\n"));
    assert_eq!(rows(&b), Vec::new());
}

/// `b` has a `missing_object` row for `b.md`, whose object `a` lost.
fn missing_on_b(remote: &MemoryRemote) -> (Replica, Replica) {
    let mut a = replica(remote, "hw-a");
    a.write("a.md", "a\n", T0);
    a.write("b.md", "b\n", T0);
    a.sync();
    remote.remove(&object_key("b\n"));
    let mut b = replica(remote, "hw-b");
    b.sync();
    assert_eq!(
        rows(&b),
        vec![("b.md".to_owned(), PendingKind::MissingObject)]
    );
    (a, b)
}

#[test]
fn a_missing_object_row_clears_when_the_winner_needs_no_install() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = missing_on_b(&remote);
    a.delete("b.md");
    a.sync();
    b.sync();
    assert_eq!(b.tree(), a.tree());
    assert_eq!(rows(&b), Vec::new());
}

/// Captures without publishing, then deletes every staged blob.
fn capture_then_lose_staged_blobs(a: &mut Replica) {
    let work = Work {
        publish: false,
        ..Work::all()
    };
    a.engine.run_until_settled(&work, LIVENESS).unwrap();
    let objects = a.dir.path().join("staging/objects");
    fs::remove_dir_all(&objects).unwrap();
    fs::create_dir_all(&objects).unwrap();
}

#[test]
fn a_lost_blob_another_replica_publishes_stops_deferring() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    a.write("a.md", "one\n", T0);
    capture_then_lose_staged_blobs(&mut a);
    a.write("a.md", "two\n", T0 + 5);
    assert_eq!(a.sync().deferred, 2);

    // `a` downloads the lost content as `b`'s file: the remote holds it now.
    b.write("b.md", "one\n", T0);
    b.sync();
    a.sync();
    assert_eq!(a.read("b.md").as_deref(), Some("one\n"));

    let report = a.sync();
    assert_eq!(report.deferred, 0);
    assert_eq!(a.engine.ledger().outbox().unwrap().len(), 0);
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("two\n"));
}

#[test]
fn the_pass_a_lost_blob_arrives_in_publishes_before_it_settles() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    a.write("a.md", "one\n", T0);
    capture_then_lose_staged_blobs(&mut a);
    a.write("a.md", "two\n", T0 + 5);
    assert_eq!(a.sync().deferred, 2);
    b.write("b.md", "one\n", T0);
    b.sync();

    // One pass downloads the lost content and publishes what waited for it.
    let report = a.sync();
    assert_eq!(a.read("b.md").as_deref(), Some("one\n"));
    assert_eq!(report.deferred, 0);
    assert_eq!(a.engine.ledger().outbox().unwrap().len(), 0);
}

#[test]
fn a_missing_object_row_clears_when_its_path_becomes_skipped() {
    let remote = MemoryRemote::new();
    let (_a, mut b) = missing_on_b(&remote);
    b.reopen_with(Box::new(remote), |config| {
        config.excludes = vec!["b.md".to_owned()];
    });
    b.sync();
    assert_eq!(rows(&b), Vec::new());
}
