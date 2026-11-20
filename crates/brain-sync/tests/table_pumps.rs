//! How the document pump retries (M3 milestone review): a write that failed
//! is tried again on a later pump, and a busy store costs one step at most
//! one lock wait however many documents are queued. Replicas with wrapped
//! `LineTable`s on the in-memory remote. Tests wait for conditions, never
//! for time.

mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use brain_sync::ledger::PendingKind;
use brain_sync::testing::{LineTable, MemoryRemote};
use brain_sync::{Capture, Work};
use support::replica::{LIVENESS, Replica, T0};
use support::tables::{TABLE, base, plain, replica, table};
use support::wrapped::{Switches, wrapped, wrapped_tables};

fn only(work: Work) -> Work {
    Work {
        capture: Capture::None,
        publish: false,
        discover: false,
        materialize: false,
        ..work
    }
}

fn materialize() -> Work {
    Work {
        materialize: true,
        ..only(Work::all())
    }
}

/// Runs B's discover cycle only, so its documents are queued but unwritten.
fn discover(b: &mut Replica) {
    b.engine
        .run_until_settled(
            &Work {
                discover: true,
                ..only(Work::all())
            },
            LIVENESS,
        )
        .expect("discover settles");
}

fn unreadable_at(replica: &Replica, path: &str) -> bool {
    replica
        .engine
        .pending()
        .expect("pending")
        .iter()
        .any(|row| row.path == path && row.kind == PendingKind::Unreadable)
}

#[test]
fn a_failed_write_is_tried_again_on_a_later_pump() {
    let remote = MemoryRemote::new();
    let switches = Arc::new(Switches::default());
    let mut a = plain(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b", wrapped(&switches));
    a.write(TABLE, &base(), T0);
    a.sync();
    b.sync();
    let edited = base().replace("beta", "from a");
    a.write(TABLE, &edited, T0 + 1_000);
    a.sync();
    discover(&mut b);
    switches.write_fail.store(1, Ordering::SeqCst);
    b.engine.step(&materialize()).expect("a step");
    assert_eq!(b.read(TABLE), Some(base()), "the write failed");
    assert!(unreadable_at(&b, TABLE), "the failure is reported");
    // No capture runs: only the pump can try again.
    b.engine
        .run_until_settled(&materialize(), LIVENESS)
        .expect("settles");
    assert_eq!(b.read(TABLE), Some(edited));
    assert!(!unreadable_at(&b, TABLE), "the row cleared");
}

const DOCS: &[&str] = &["data/a.txt", "data/b.txt", "data/c.txt"];

#[test]
fn a_busy_store_is_waited_on_once_per_step() {
    let remote = MemoryRemote::new();
    let quiet = Arc::new(Switches::default());
    let switches = Arc::new(Switches::default());
    let mut a = replica(
        &remote,
        "hw-a",
        wrapped_tables(&quiet, LineTable::new, DOCS),
    );
    let mut b = replica(
        &remote,
        "hw-b",
        wrapped_tables(&switches, LineTable::new, DOCS),
    );
    for doc in DOCS {
        a.write(doc, &table(&[("r1", "", ""), ("r1", "name", doc)]), T0);
    }
    a.sync();
    discover(&mut b);
    switches.write_busy.store(usize::MAX, Ordering::SeqCst);
    let before = switches.writes.load(Ordering::SeqCst);
    for step in 1..=3 {
        let report = b.engine.step(&materialize()).expect("a step");
        assert!(!report.settled, "queued documents keep the step unsettled");
        assert_eq!(
            switches.writes.load(Ordering::SeqCst) - before,
            step,
            "one store wait per step"
        );
    }
    switches.write_busy.store(0, Ordering::SeqCst);
    b.engine
        .run_until_settled(&materialize(), LIVENESS)
        .expect("settles once the store is free");
    for doc in DOCS {
        assert_eq!(b.read(doc), a.read(doc), "{doc}");
    }
}
