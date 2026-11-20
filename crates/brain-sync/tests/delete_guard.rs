//! Tombstones and the delete guard (plan unit M2.2, design 4.5 "Unknown is
//! not empty"). Tests wait for conditions, never for time.

mod support;

use std::fs;

use brain_sync::{Capture, RelPath, Work};
use brain_sync::ledger::{PendingKind, PendingRow};
use brain_sync::testing::MemoryRemote;
use support::replica::{LIVENESS, Replica, T0, workspace};

fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::new(Box::new(remote.clone()), workspace(1), hardware)
}

fn rows(replica: &Replica) -> Vec<PendingRow> {
    replica.engine.pending().expect("read the pending rows")
}

fn kinds(replica: &Replica) -> Vec<(String, PendingKind)> {
    rows(replica)
        .into_iter()
        .map(|PendingRow { path, kind, .. }| (path, kind))
        .collect()
}

fn count(replica: &Replica) -> usize {
    replica.tree().len()
}

/// `a` writes `n` notes and publishes them; `b` installs them.
fn published(remote: &MemoryRemote, n: usize) -> (Replica, Replica) {
    let mut a = replica(remote, "hw-a");
    for k in 0..n {
        a.write(&format!("notes/n{k}.md"), &format!("{k}\n"), T0);
    }
    a.sync();
    let mut b = replica(remote, "hw-b");
    b.sync();
    assert_eq!(count(&b), n);
    (a, b)
}

fn delete_notes(a: &Replica, range: std::ops::Range<usize>) {
    for k in range {
        a.delete(&format!("notes/n{k}.md"));
    }
}

fn confirmed() -> Work {
    Work {
        confirm_deletes: true,
        ..Work::all()
    }
}

#[test]
fn a_missing_root_emits_no_tombstones() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = published(&remote, 20);
    let away = a.dir.path().join("away");
    fs::rename(a.root(), &away).unwrap();
    let report = a.sync();
    assert_eq!(report.captured, 0);
    assert_eq!(kinds(&a), vec![(".".to_owned(), PendingKind::Unreadable)]);

    fs::rename(&away, a.root()).unwrap();
    let report = a.sync();
    assert_eq!(report.captured, 0);
    assert!(rows(&a).is_empty(), "{:?}", rows(&a));
    b.sync();
    assert_eq!(count(&a), 20);
    assert_eq!(count(&b), 20);
}

#[test]
fn a_root_that_is_not_a_directory_emits_no_tombstones() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = published(&remote, 20);
    let away = a.dir.path().join("away");
    fs::rename(a.root(), &away).unwrap();
    fs::write(a.root(), "not a directory\n").unwrap();
    let report = a.sync();
    assert_eq!(report.captured, 0);
    assert_eq!(kinds(&a), vec![(".".to_owned(), PendingKind::Unreadable)]);
    b.sync();
    assert_eq!(count(&b), 20);
}

#[test]
fn an_empty_root_with_a_populated_index_trips_the_guard() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = published(&remote, 100);
    delete_notes(&a, 0..100);
    let report = a.sync();
    assert_eq!(report.captured, 0);
    let pending = rows(&a);
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].path, ".");
    assert_eq!(pending[0].kind, PendingKind::DeleteGuard);
    assert_eq!(pending[0].detail, "100");

    b.sync();
    assert_eq!(count(&b), 100);
}

#[test]
fn confirming_publishes_the_held_deletes() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = published(&remote, 100);
    delete_notes(&a, 0..100);
    a.sync();
    assert_eq!(kinds(&a), vec![(".".to_owned(), PendingKind::DeleteGuard)]);

    let report = a.engine.run_until_settled(&confirmed(), LIVENESS).unwrap();
    assert_eq!(report.captured, 1);
    assert_eq!(report.published, 1);
    assert!(rows(&a).is_empty(), "{:?}", rows(&a));
    b.sync();
    assert_eq!(count(&b), 0);
}

#[test]
fn a_few_deletes_are_never_blocked() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = published(&remote, 4);
    delete_notes(&a, 0..3);
    let report = a.sync();
    assert_eq!(report.captured, 1);
    assert!(rows(&a).is_empty(), "{:?}", rows(&a));
    b.sync();
    assert_eq!(count(&b), 1);
}

#[test]
fn deletes_within_the_percentage_are_recorded() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = published(&remote, 100);
    delete_notes(&a, 0..40);
    let report = a.sync();
    assert_eq!(report.captured, 1);
    assert!(rows(&a).is_empty(), "{:?}", rows(&a));
    b.sync();
    assert_eq!(count(&b), 60);
}

#[test]
fn other_changes_in_a_guarded_pass_still_publish() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = published(&remote, 101);
    delete_notes(&a, 0..100);
    a.write("notes/n100.md", "edited\n", T0 + 1_000);
    let report = a.sync();
    assert_eq!(report.captured, 1);
    assert_eq!(kinds(&a), vec![(".".to_owned(), PendingKind::DeleteGuard)]);
    b.sync();
    assert_eq!(count(&b), 101);
    assert_eq!(b.read("notes/n100.md").as_deref(), Some("edited\n"));
}

#[test]
fn a_file_over_max_size_is_never_tombstoned() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("big.bin", &"x".repeat(200), T0);
    a.write("small.md", "small\n", T0);
    a.sync();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    assert_eq!(count(&b), 2);

    a.reopen_with(Box::new(remote), |config| config.max_size = Some(100));
    a.delete("big.bin");
    let report = a.sync();
    assert_eq!(report.captured, 0);
    b.sync();
    assert_eq!(count(&b), 2);
}

#[test]
fn the_guard_percentage_is_configurable() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = published(&remote, 100);
    a.reopen_with(Box::new(remote), |config| config.max_delete_percent = 30);
    delete_notes(&a, 0..40);
    let report = a.sync();
    assert_eq!(report.captured, 0);
    assert_eq!(rows(&a)[0].detail, "40");
    b.sync();
    assert_eq!(count(&b), 100);
}

#[test]
fn a_held_deletion_never_beats_a_newer_remote_edit() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = published(&remote, 100);
    delete_notes(&a, 0..100);
    a.sync();
    assert_eq!(kinds(&a), vec![(".".to_owned(), PendingKind::DeleteGuard)]);

    b.write("notes/n5.md", "edited on b\n", T0 + 1_000);
    b.sync();
    a.sync();
    b.sync();
    assert_eq!(b.read("notes/n5.md").as_deref(), Some("edited on b\n"));
    assert_eq!(count(&b), 100, "nothing was deleted");
    assert_eq!(
        a.read("notes/n5.md").as_deref(),
        Some("edited on b\n"),
        "the newer edit re-creates the file the held deletion removed"
    );
    assert_eq!(kinds(&a), vec![(".".to_owned(), PendingKind::DeleteGuard)]);
}

#[test]
fn a_hinted_pass_never_records_a_held_deletion() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = published(&remote, 100);
    delete_notes(&a, 0..100);
    a.sync();
    a.engine
        .hint(&[RelPath::new("notes/n7.md").unwrap()])
        .unwrap();
    let hints = Work {
        capture: Capture::Hints,
        discover: false,
        ..Work::all()
    };
    let report = a.engine.run_until_settled(&hints, LIVENESS).unwrap();
    assert_eq!(report.captured, 0);
    assert_eq!(kinds(&a), vec![(".".to_owned(), PendingKind::DeleteGuard)]);
    b.sync();
    assert_eq!(count(&b), 100);

    let report = a.engine.run_until_settled(&confirmed(), LIVENESS).unwrap();
    assert_eq!(report.captured, 1);
    b.sync();
    assert_eq!(count(&b), 0);
}
