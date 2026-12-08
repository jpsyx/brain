//! What keeps a document write safe (plan unit M3.2, unit review): the
//! journal after a crash, the path a write goes through, a required table
//! missing at write time, and a busy store. Two replicas on the in-memory
//! remote. Tests wait for conditions, never for time.

mod support;

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use brain_sync::ledger::PendingKind;
use brain_sync::testing::{CrashPoint, Crashed, Hooks, LineTable, MemoryRemote};
use brain_sync::{Capture, Value, Work};
use support::replica::{LIVENESS, Replica, T0};
use support::tables::{TABLE, base, fields, line, new_revisions, plain, replica, revisions, table};
use support::wrapped::{Switches, wrapped};

fn sync_both(a: &mut Replica, b: &mut Replica) {
    for _ in 0..2 {
        a.sync();
        b.sync();
    }
}

fn with_r1(name: &str, code: &str) -> String {
    table(&[
        ("r1", "", ""),
        ("r1", "code", code),
        ("r1", "name", name),
        ("r2", "", ""),
        ("r2", "name", "beta"),
    ])
}

fn value(replica: &Replica, row: &str, name: &str) -> Option<String> {
    fields(replica)
        .get(&(row.to_owned(), name.to_owned()))
        .cloned()
}

fn only(work: Work) -> Work {
    Work {
        capture: Capture::None,
        publish: false,
        discover: false,
        materialize: false,
        ..work
    }
}

/// A plain replica and a [`wrapped`] one share [`base`]; A then edits
/// `r1.name` and publishes it.
fn with_switches(remote: &MemoryRemote, switches: &Arc<Switches>) -> (Replica, Replica) {
    let mut a = plain(remote, "hw-a");
    let mut b = replica(remote, "hw-b", wrapped(switches));
    a.write(TABLE, &base(), T0);
    a.sync();
    b.sync();
    assert_eq!(b.read(TABLE), Some(base()));
    a.write(TABLE, &with_r1("from a", "x"), T0 + 1_000);
    a.sync();
    (a, b)
}

/// B dies inside its write of A's edit, after `decide` and before the
/// file is written.
fn die_before_the_rename(b: &mut Replica, switches: &Switches) {
    switches.die_after_decide.store(true, Ordering::SeqCst);
    let died = catch_unwind(AssertUnwindSafe(|| b.try_sync()));
    assert!(died.is_err(), "B dies inside the write");
    assert_eq!(b.read(TABLE), Some(base()), "the file was not written");
}

#[test]
fn a_crash_before_the_rename_then_a_user_save_keeps_the_remote_edit() {
    let remote = MemoryRemote::new();
    let switches = Arc::new(Switches::default());
    let (mut a, mut b) = with_switches(&remote, &switches);
    die_before_the_rename(&mut b, &switches);
    // While B is down, the user saves another field.
    b.write(TABLE, &with_r1("alpha", "from b"), T0 + 2_000);
    b.reopen(Box::new(remote));
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(value(replica, "r1", "code").as_deref(), Some("from b"));
        assert_eq!(value(replica, "r1", "name").as_deref(), Some("from a"));
    }
}

#[test]
fn a_write_that_never_happened_is_dropped_from_the_journal() {
    let remote = MemoryRemote::new();
    let switches = Arc::new(Switches::default());
    let (mut a, mut b) = with_switches(&remote, &switches);
    die_before_the_rename(&mut b, &switches);
    assert_eq!(b.engine.ledger().document_writes().unwrap().len(), 1);
    b.reopen(Box::new(remote));
    assert_eq!(b.engine.ledger().document_writes().unwrap().len(), 0);
    sync_both(&mut a, &mut b);
    assert_eq!(b.read(TABLE), Some(with_r1("from a", "x")));
}

#[test]
fn a_document_under_a_symlinked_directory_is_never_written() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    let mut b = plain(&remote, "hw-b");
    let outside = tempfile::tempdir().unwrap();
    let private = table(&[("secret", "", ""), ("secret", "name", "outside data")]);
    fs::write(outside.path().join("table.txt"), &private).unwrap();
    std::os::unix::fs::symlink(outside.path(), b.root().join("data")).unwrap();
    a.write(TABLE, &base(), T0);
    a.sync();
    b.sync();
    a.sync();
    let after = fs::read_to_string(outside.path().join("table.txt")).unwrap();
    assert_eq!(after, private, "nothing outside the root is written");
    assert_eq!(a.read(TABLE), Some(base()), "nothing outside is published");
    let unsupported = b
        .engine
        .pending()
        .unwrap()
        .into_iter()
        .any(|row| row.path == "data" && row.kind == PendingKind::Unsupported);
    assert!(unsupported, "{:?}", b.engine.pending().unwrap());
}

#[test]
fn a_required_table_missing_at_write_time_is_never_a_mass_delete() {
    let remote = MemoryRemote::new();
    let required = || line(|path| LineTable::new(path).required());
    let mut a = replica(&remote, "hw-a", required());
    let mut b = replica(&remote, "hw-b", required());
    a.write(TABLE, &base(), T0);
    a.sync();
    b.sync();
    a.write(TABLE, &with_r1("from a", "x"), T0 + 1_000);
    a.sync();
    let before = revisions(&remote);
    b.delete(TABLE);
    b.engine
        .run_until_settled(
            &Work {
                discover: true,
                materialize: true,
                publish: true,
                ..only(Work::all())
            },
            LIVENESS,
        )
        .expect("settles");
    let deletes: Vec<_> = new_revisions(&remote, &before)
        .into_iter()
        .flat_map(|revision| revision.mutations)
        .filter(|mutation| mutation.value == Value::Deleted)
        .collect();
    assert!(deletes.is_empty(), "no tombstones: {deletes:?}");
    assert_eq!(
        b.read(TABLE),
        None,
        "a missing required table is not created"
    );
    let invalid = b
        .engine
        .pending()
        .unwrap()
        .into_iter()
        .any(|row| row.path == TABLE && row.kind == PendingKind::InvalidTable);
    assert!(invalid, "{:?}", b.engine.pending().unwrap());
}

#[test]
fn a_busy_store_at_capture_hints_the_path_again() {
    let remote = MemoryRemote::new();
    let switches = Arc::new(Switches::default());
    let (_a, mut b) = with_switches(&remote, &switches);
    b.sync();
    b.write(TABLE, &with_r1("from a", "from b"), T0 + 2_000);
    switches.read_busy.store(2, Ordering::SeqCst);
    let first = b
        .engine
        .step(&Work {
            capture: Capture::Reconcile,
            ..only(Work::all())
        })
        .expect("a step");
    assert_eq!(first.captured, 0);
    assert!(!first.settled, "the busy path is hinted again");
    let rest = b
        .engine
        .run_until_settled(
            &Work {
                capture: Capture::Hints,
                ..only(Work::all())
            },
            LIVENESS,
        )
        .expect("settles once the store is free");
    assert_eq!(rest.captured, 1);
}

#[test]
fn a_busy_store_at_write_keeps_the_step_unsettled() {
    let remote = MemoryRemote::new();
    let switches = Arc::new(Switches::default());
    let (_a, mut b) = with_switches(&remote, &switches);
    b.engine
        .run_until_settled(
            &Work {
                discover: true,
                ..only(Work::all())
            },
            LIVENESS,
        )
        .expect("discover settles");
    switches.write_busy.store(2, Ordering::SeqCst);
    let materialize = Work {
        materialize: true,
        ..only(Work::all())
    };
    let first = b.engine.step(&materialize).expect("a step");
    assert!(!first.settled, "a busy store keeps the step unsettled");
    assert_eq!(b.read(TABLE), Some(base()));
    b.engine
        .run_until_settled(&materialize, LIVENESS)
        .expect("settles once the store is free");
    assert_eq!(b.read(TABLE), Some(with_r1("from a", "x")));
}

#[test]
fn a_decide_the_delete_guard_stops_returns_busy() {
    let remote = MemoryRemote::new();
    let switches = Arc::new(Switches::default());
    let mut a = replica(&remote, "hw-a", wrapped(&switches));
    let mut b = plain(&remote, "hw-b");
    let names: Vec<String> = (0..30).map(|n| format!("r{n:02}")).collect();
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
    a.write(TABLE, &lines(&names, "n"), T0);
    a.sync();
    b.sync();
    a.write(TABLE, &lines(&names[..10], "n"), T0 + 1_000);
    a.sync();
    b.write(TABLE, &lines(&names, "from b"), T0 + 2_000);
    b.sync();
    a.sync();
    let errors = switches.decide_errors.lock().unwrap().clone();
    assert!(!errors.is_empty(), "A's write was stopped");
    assert!(errors.iter().all(|error| error == "Busy"), "{errors:?}");
}

/// A crash after a document's revision and before its index update leaves
/// the old entry. Saving the old bytes again is a new edit, not a clean
/// document (found with the simulation's file twin, seed 1653).
#[test]
fn saving_the_bytes_a_stale_entry_names_after_a_crash_is_an_edit() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    let mut b = plain(&remote, "hw-b");
    a.write(TABLE, &base(), T0);
    sync_both(&mut a, &mut b);
    a.write(TABLE, &with_r1("changed", "x"), T0 + 1_000);
    a.engine.set_test_hooks(Hooks {
        crash_at: Some(CrashPoint::AfterLocalRevision),
        ..Hooks::default()
    });
    let crashed = a.try_sync().expect_err("the step crashes");
    assert!(crashed.downcast_ref::<Crashed>().is_some(), "{crashed:#}");
    a.reopen(Box::new(remote));
    a.write(TABLE, &base(), T0 + 2_000);

    sync_both(&mut a, &mut b);
    assert_eq!(value(&a, "r1", "name").as_deref(), Some("alpha"));
    assert_eq!(value(&b, "r1", "name").as_deref(), Some("alpha"));
}

/// R4 inside the write: an editor saves after the adapter read the file and
/// before its rename. The rename must not replace the save; the next write's
/// `decide` captures it.
#[test]
fn a_save_between_the_adapter_read_and_its_rename_is_kept() {
    let remote = MemoryRemote::new();
    let switches = Arc::new(Switches::default());
    let (mut a, mut b) = with_switches(&remote, &switches);
    let saved = table(&[
        ("r1", "", ""),
        ("r1", "code", "x"),
        ("r1", "name", "alpha"),
        ("r2", "", ""),
        ("r2", "name", "saved by the user"),
    ]);
    *switches.save_after_decide.lock().unwrap() = Some(saved);
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(
            value(replica, "r2", "name").as_deref(),
            Some("saved by the user"),
            "{:?}",
            replica.read(TABLE)
        );
        assert_eq!(value(replica, "r1", "name").as_deref(), Some("from a"));
    }
}
