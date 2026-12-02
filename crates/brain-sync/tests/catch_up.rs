//! Catching up on a long log (M7.5, final review I4). A reader whose cursor
//! is further back than its head lists has the stream's log listed by a job
//! in the listing slot: no step waits for it, the other streams go on
//! meanwhile, the pass does not settle until it is done, and a failed listing
//! is tried again later. Tests wait for conditions, never for time.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use brain_sync::testing::{Hooks, MemoryRemote};
use brain_sync::{Capture, StreamId, Work};
use support::long_log::{self, LongLog};
use support::recording::Recording;
use support::replica::{LIVENESS, Replica, T0, wait_until, workspace};

fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::new(Box::new(remote.clone()), workspace(1), hardware)
}

/// A writer with 70 segments, whose head lists the newest 64 only.
fn far_ahead(remote: &MemoryRemote) -> Replica {
    let mut a = replica(remote, "hw-a");
    for n in 0..70 {
        a.write(&format!("n{n:02}.md"), &format!("{n}\n"), T0);
        a.sync();
    }
    a
}

fn cursor(reader: &Replica, stream: StreamId) -> u64 {
    reader
        .engine
        .ledger()
        .cursor(stream)
        .expect("read a cursor")
        .map_or(0, |cursor| cursor.seq)
}

/// Steps until settled, as `run_until_settled` does but without its pause,
/// calling `between` after each step that did not settle. Fails on a step
/// error or a discover error.
fn settle(reader: &mut Replica, limit: Duration, mut between: impl FnMut(&Replica)) {
    let deadline = Instant::now() + limit;
    let mut work = Work::all();
    loop {
        let report = reader
            .engine
            .step(&work)
            .expect("a listing never fails the step");
        work = Work {
            capture: Capture::Hints,
            discover: false,
            ..Work::all()
        };
        assert_eq!(report.discover_error, None);
        if report.settled {
            return;
        }
        assert!(Instant::now() < deadline, "not settled within {limit:?}");
        between(reader);
    }
}

#[test]
fn a_held_log_listing_keeps_the_pass_open_but_never_holds_a_step() {
    let remote = MemoryRemote::new();
    let a = far_ahead(&remote);
    let mut c = replica(&remote, "hw-c");
    c.write("c.md", "c\n", T0);
    c.sync();
    let (a_stream, c_stream) = (a.engine.ledger().stream(), c.engine.ledger().stream());

    remote.hold("list:");
    let (recording, gets) = Recording::new(Box::new(remote.clone()));
    let mut b = Replica::new(Box::new(recording), workspace(1), "hw-b");
    let label = format!("the listing of logs/{a_stream}/");
    let mut listing = false;
    wait_until(|| {
        let report = b.engine.step(&Work::all()).expect("a step");
        assert!(!report.settled, "the pass waits for the listing");
        listing |= report
            .transfers
            .iter()
            .any(|transfer| transfer.label == label && !transfer.upload);
        listing && cursor(&b, c_stream) == 1
    });
    for _ in 0..20 {
        let report = b.engine.step(&Work::all()).expect("a step");
        assert!(!report.settled, "the pass waits for the listing");
    }
    assert_eq!(cursor(&b, a_stream), 0, "nothing of the listed stream yet");

    remote.release("list:");
    b.sync();
    assert_eq!(
        b.tree(),
        c.tree(),
        "the same result as a listing that never waited"
    );
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(cursor(&b, c_stream), 1);
    assert_eq!(
        gets.under(&format!("logs/{a_stream}/")),
        70,
        "every segment fetched once"
    );
}

#[test]
fn a_failed_log_listing_is_tried_again_and_never_fails_the_step() {
    let remote = MemoryRemote::new();
    let a = far_ahead(&remote);
    let stream = a.engine.ledger().stream();
    remote.fail_lists(&format!("logs/{stream}"), 1);
    remote.fail_jobs("list:", 1);
    let mut b = replica(&remote, "hw-b");
    settle(&mut b, LIVENESS, |b| b.clock.advance(1_000));
    assert_eq!(b.tree(), a.tree());
    assert_eq!(cursor(&b, stream), 70);
}

#[test]
fn a_long_log_is_listed_keeping_only_the_names_past_the_cursor() {
    const LONG: Duration = Duration::from_secs(300);
    let remote = MemoryRemote::new();
    let mut log = LongLog::new(&remote);
    log.publish(9_900, T0);
    let kept = Arc::new(AtomicUsize::new(0));
    let mut b = replica(&remote, "hw-b");
    b.engine.set_test_hooks(Hooks {
        listing_kept: Some(Arc::clone(&kept)),
        ..Hooks::default()
    });
    settle(&mut b, LONG, |_| {});
    assert_eq!(cursor(&b, log.stream), 9_900);
    assert_eq!(
        kept.load(Ordering::Relaxed),
        9_900,
        "a new reader needs all"
    );

    log.publish(100, T0);
    kept.store(0, Ordering::Relaxed);
    settle(&mut b, LONG, |_| {});
    assert_eq!(cursor(&b, log.stream), 10_000);
    assert_eq!(
        kept.load(Ordering::Relaxed),
        100,
        "of 10,000 names, only those past the cursor are kept"
    );
    assert_eq!(
        b.read(long_log::PATH).as_deref(),
        Some(long_log::content(10_000).as_str())
    );
}
