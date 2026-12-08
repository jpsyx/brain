//! Catching up on a long log (M7.5, final review I4, and M7.6 B9 and B12). A
//! reader whose cursor is further back than its head lists hands the stream
//! to a catch-up beside the discover cycle, which lists the stream's log by a
//! job in the listing slot: no step waits for it and the other streams go on
//! meanwhile. Before first contact the cycle waits for the catch-up and a
//! failure is the step's error. After it the cycle completes without it, new
//! cycles discover other streams' changes while it lists, a failure drops it
//! as a discover error, waiting for the slot is no error, and the stream
//! joins later cycles with its listed segments, a slice per cycle; a slice's
//! cycle leaves parked blobs parked, and a slice that fails drops the
//! catch-up. A catch-up keeps the pass unsettled. After first contact files
//! also install while a cycle fetches heads or segments (B12). A genesis,
//! catch-ups and repair take the listing slot in first-come turns (B11).
//! Tests wait for conditions, never for time.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use brain_sync::layout;
use brain_sync::ledger::PendingKind;
use brain_sync::testing::{Hooks, MemoryRemote};
use brain_sync::{Capture, Work};
use support::genesis::{first_mac, mirrored_notes};
use support::lagging::{cursor, far_ahead, published, replica};
use support::long_log::{self, LongLog};
use support::recording::Recording;
use support::replica::{LIVENESS, Replica, T0, upload, wait_until, workspace};
use support::runner::object_key;

fn contacted(reader: &Replica) -> bool {
    reader.engine.ledger().contacted().expect("read contact")
}

/// What a run of steps reported.
#[derive(Default)]
struct Errors {
    step: Vec<String>,
    discover: Vec<String>,
}

/// Steps until settled, as `run_until_settled` does but without its pause
/// and without stopping at an error, calling `between` after each step
/// that did not settle.
fn settle(reader: &mut Replica, limit: Duration, mut between: impl FnMut(&Replica)) -> Errors {
    let deadline = Instant::now() + limit;
    let mut errors = Errors::default();
    let mut work = Work::all();
    loop {
        let step = reader.engine.step(&work);
        work = Work {
            capture: Capture::Hints,
            discover: false,
            ..Work::all()
        };
        match step {
            Ok(report) if report.settled => {
                errors.discover.extend(report.discover_error);
                return errors;
            }
            Ok(report) => errors.discover.extend(report.discover_error),
            Err(error) => errors.step.push(format!("{error:#}")),
        }
        assert!(Instant::now() < deadline, "not settled within {limit:?}");
        between(reader);
    }
}

#[test]
fn a_held_log_listing_keeps_a_first_contact_open_but_never_holds_a_step() {
    let remote = MemoryRemote::new();
    let a = far_ahead(&remote, "hw-a");
    let c = published(&remote, "hw-c", "c.md");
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
    assert!(!contacted(&b), "first contact waits for every stream (C16)");
    assert_eq!(
        b.read("c.md"),
        None,
        "nothing installs before first contact"
    );

    remote.release("list:");
    b.sync();
    assert!(contacted(&b));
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
fn before_first_contact_a_failed_listing_is_reported_and_tried_again() {
    let remote = MemoryRemote::new();
    let a = far_ahead(&remote, "hw-a");
    let stream = a.engine.ledger().stream();
    remote.fail_lists(&format!("logs/{stream}"), 1);
    remote.fail_jobs("list:", 1);
    let mut b = replica(&remote, "hw-b");
    let errors = settle(&mut b, LIVENESS, |b| b.clock.advance(1_000));
    assert_eq!(errors.step.len(), 2, "each failure is reported once");
    assert!(
        errors
            .step
            .iter()
            .all(|error| error.contains(&format!("logs/{stream}/"))),
        "{:?}",
        errors.step
    );
    assert_eq!(errors.discover.len(), 0);
    assert!(contacted(&b));
    assert_eq!(b.tree(), a.tree());
    assert_eq!(cursor(&b, stream), 70);
}

#[test]
fn after_contact_other_streams_install_while_a_listing_runs() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let c = published(&remote, "hw-c", "c.md");
    let a_stream = a.engine.ledger().stream();

    remote.hold("list:");
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        assert!(!report.settled, "the pass waits for the listing");
        b.read("c.md").is_some()
    });
    assert_eq!(cursor(&b, a_stream), 0, "the listing is still held");

    remote.release("list:");
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(b.tree(), c.tree());
}

#[test]
fn after_contact_a_listing_that_keeps_failing_ends_its_stream_and_others_go_on() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let mut c = published(&remote, "hw-c", "c.md");
    let a_stream = a.engine.ledger().stream();

    remote.fail_jobs("list:", u32::MAX);
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty(), "{:?}", errors.step);
    assert_eq!(errors.discover.len(), 1, "{:?}", errors.discover);
    assert!(errors.discover[0].contains(&a_stream.to_string()));
    assert_eq!(b.read("c.md").as_deref(), Some("c.md\n"));
    assert_eq!(cursor(&b, a_stream), 0);
    let report = b
        .engine
        .step(&Work {
            discover: false,
            ..Work::all()
        })
        .expect("a step");
    assert!(
        report.settled,
        "no catch-up survives a failure, so the pass settles"
    );

    c.write("d.md", "d.md\n", T0);
    c.sync();
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert_eq!(errors.discover.len(), 1, "the next poll runs and reports");
    assert_eq!(
        b.read("d.md").as_deref(),
        Some("d.md\n"),
        "a new edit arrives"
    );

    remote.fail_jobs("list:", 0);
    b.clock.advance(60_000);
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(b.tree(), c.tree());
}

#[test]
fn after_contact_a_listing_slot_held_by_a_genesis_is_a_wait() {
    let remote = MemoryRemote::new();
    let mut b = first_mac(Box::new(remote.clone()));
    mirrored_notes(&b, &remote, 2);
    remote.hold("legacy:");
    wait_until(|| {
        let report = b.engine.step(&Work::all()).expect("a step");
        contacted(&b)
            && report
                .transfers
                .iter()
                .any(|transfer| !transfer.upload && transfer.label.contains("legacy"))
    });
    let a = far_ahead(&remote, "hw-x");
    let _c = published(&remote, "hw-c", "c.md");
    let a_stream = a.engine.ledger().stream();

    let mut discover = Vec::new();
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        discover.extend(report.discover_error);
        b.read("c.md").is_some()
    });
    assert!(
        discover.is_empty(),
        "waiting for the slot is no error: {discover:?}"
    );
    assert_eq!(cursor(&b, a_stream), 0, "the catch-up waits for the slot");

    remote.release("legacy:");
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(
        errors.step.is_empty() && errors.discover.is_empty(),
        "{:?} {:?}",
        errors.step,
        errors.discover
    );
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(b.read("n69.md").as_deref(), Some("69\n"));
}

#[test]
fn genesis_catch_up_and_repair_take_the_slot_in_turn() {
    let remote = MemoryRemote::new();
    let mut b = first_mac(Box::new(remote.clone()));
    mirrored_notes(&b, &remote, 2);
    remote.hold("legacy:");
    wait_until(|| {
        let report = b.engine.step(&Work::all()).expect("a step");
        contacted(&b)
            && report
                .transfers
                .iter()
                .any(|transfer| transfer.label == "the legacy tree's listing")
    });

    // Repair asks first: one step lists heads/, the next queues its first log.
    // It needs a stream under heads/: this Mac's blobs wait for the legacy
    // listing, so its own head is not there yet.
    let _c = published(&remote, "hw-c", "c.md");
    let quiet = Work {
        discover: false,
        ..Work::all()
    };
    b.engine.request_repair();
    for _ in 0..3 {
        b.engine.step(&quiet).expect("a step");
    }
    // A catch-up asks after it: two completed cycles make sure one started
    // after the far stream's head existed.
    let a = far_ahead(&remote, "hw-x");
    let a_stream = a.engine.ledger().stream();
    let mut checked = 0;
    let mut genesis_lists = false;
    wait_until(|| {
        let report = b.engine.step(&Work::all()).expect("a step");
        checked += usize::from(report.checked);
        genesis_lists = report
            .transfers
            .iter()
            .any(|transfer| transfer.label == "the legacy tree's listing");
        checked >= 2
    });
    assert_eq!(cursor(&b, a_stream), 0, "the catch-up waits for the slot");
    assert!(genesis_lists, "the held legacy listing has the slot");

    remote.release("legacy:");
    // The held listing has the slot until now; once released it may end
    // within the next step and never show again.
    let mut order = vec!["genesis"];
    wait_until(|| {
        let report = b.engine.step(&quiet).expect("a step");
        for transfer in &report.transfers {
            let who = if transfer.label == "the legacy tree's listing" {
                "genesis"
            } else if transfer.label.starts_with("the repair listing of logs/") {
                "repair"
            } else if transfer.label.starts_with("the listing of logs/") {
                "catch-up"
            } else {
                continue;
            };
            if order.last() != Some(&who) {
                order.push(who);
            }
        }
        order.len() >= 3
    });
    assert_eq!(order[..3], ["genesis", "repair", "catch-up"], "{order:?}");
}

#[test]
fn after_contact_a_held_listing_lets_the_cycle_complete() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let mut c = published(&remote, "hw-c", "c.md");
    let a_stream = a.engine.ledger().stream();

    remote.hold("list:");
    let mut work = Work::all();
    let mut checked = false;
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        assert!(!report.settled, "the pass waits for the catch-up (Q1)");
        assert_eq!(report.discover_error, None);
        checked |= report.checked;
        checked && b.read("c.md").is_some()
    });

    // A change published now is discovered while the listing is still held.
    c.write("d.md", "d.md\n", T0);
    c.sync();
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        assert!(!report.settled, "the pass waits for the catch-up (Q1)");
        b.read("d.md").is_some()
    });
    assert_eq!(cursor(&b, a_stream), 0, "the listing is still held");

    remote.release("list:");
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(b.tree(), c.tree());
}

#[test]
fn a_catch_up_whose_head_is_gone_is_dropped() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    remote.hold("list:");
    let label = format!("the listing of logs/{a_stream}/");
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        report
            .transfers
            .iter()
            .any(|transfer| transfer.label == label)
    });

    remote.remove(&layout::head(&a_stream));
    remote.release("list:");
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, a_stream), 0, "nothing lists the stream any more");
}

#[test]
fn a_ready_catch_up_waits_after_a_failed_heads_listing() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    b.engine.set_test_hooks(Hooks {
        unpaced_polls: true,
        ..Hooks::default()
    });
    remote.hold("list:");
    let label = format!("the listing of logs/{a_stream}/");
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        report
            .transfers
            .iter()
            .any(|transfer| transfer.label == label)
    });

    remote.fail_lists("heads", u32::MAX);
    remote.release("list:");
    let quiet = Work {
        discover: false,
        ..Work::all()
    };
    let mut errors = Vec::new();
    for _ in 0..50 {
        errors.extend(b.engine.step(&quiet).expect("a step").discover_error);
    }
    assert_eq!(
        errors.len(),
        1,
        "a ready catch-up lists heads/ again only after the delay: {errors:?}"
    );

    remote.fail_lists("heads", 0);
    b.clock.advance(1_000);
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, a_stream), 70);
}

#[test]
fn a_long_log_is_listed_keeping_only_the_names_past_the_cursor() {
    const LONG: Duration = Duration::from_secs(300);
    let remote = MemoryRemote::new();
    let mut log = LongLog::new(&remote);
    log.publish(9_900, T0);
    let kept = Arc::new(AtomicUsize::new(0));
    let (recording, gets) = Recording::new(Box::new(remote));
    let mut b = Replica::new(Box::new(recording), workspace(1), "hw-b");
    b.engine.set_test_hooks(Hooks {
        listing_kept: Some(Arc::clone(&kept)),
        ..Hooks::default()
    });
    let errors = settle(&mut b, LONG, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, log.stream), 9_900);
    assert_eq!(
        kept.load(Ordering::Relaxed),
        9_900,
        "a new reader needs all"
    );

    log.publish(100, T0);
    kept.store(0, Ordering::Relaxed);
    let errors = settle(&mut b, LONG, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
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

    // A window smaller than the gap lists again until the gap is covered (M7.6 B10).
    b.engine.set_test_hooks(Hooks {
        listing_kept: Some(Arc::clone(&kept)),
        catch_up_window: Some(8),
        ..Hooks::default()
    });
    kept.store(0, Ordering::Relaxed);
    let prefix = format!("logs/{}", log.stream);
    let listed = gets.lists_under(&prefix);
    log.publish(80, T0);
    let errors = settle(&mut b, LONG, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, log.stream), 10_080);
    assert!(
        kept.load(Ordering::Relaxed) <= 8,
        "a window keeps at most 8 names"
    );
    assert!(
        gets.lists_under(&prefix) - listed >= 2,
        "a window of 8 lists an 80-segment gap more than once"
    );
    assert_eq!(
        b.read(long_log::PATH).as_deref(),
        Some(long_log::content(10_080).as_str())
    );
}

#[test]
fn downloads_go_on_while_a_cycle_fetches_after_contact() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let _a = published(&remote, "hw-a", "x.md");
    let mut c = published(&remote, "hw-c", "c.md");
    let c_stream = c.engine.ledger().stream();

    // One cycle discovers x.md and c.md; nothing downloads them yet.
    let discover_only = Work {
        materialize: false,
        ..Work::all()
    };
    let mut work = discover_only;
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..discover_only
        };
        report.checked
    });
    assert_eq!(b.read("x.md"), None);

    // The next cycle waits on c's new segment while x.md and c.md install.
    c.write("d.md", "d.md\n", T0);
    c.sync();
    let held = format!("logs/{c_stream}/");
    remote.hold(&held);
    let mut work = Work::all();
    wait_until(|| {
        b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        b.read("x.md").is_some() && b.read("c.md").is_some()
    });
    assert_eq!(b.read("d.md"), None, "c's new segment is still held");
    assert_eq!(cursor(&b, c_stream), 1);

    remote.release(&held);
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(b.tree(), c.tree());
}

#[test]
fn a_catch_up_is_applied_in_slices() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let mut c = published(&remote, "hw-c", "c.md");
    let a_stream = a.engine.ledger().stream();
    b.engine.set_test_hooks(Hooks {
        catch_up_slice: Some(2),
        ..Hooks::default()
    });

    // A step in which b lists something starts a cycle (or a catch-up's
    // listing), and a cycle inserts its segments in later steps.
    let mut work = Work::all();
    let mut at_last_start = 0;
    let mut c_edited = false;
    let mut d_while_catching_up = false;
    wait_until(|| {
        let lists = remote.counts().lists;
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        let now = cursor(&b, a_stream);
        if remote.counts().lists > lists {
            assert!(
                now - at_last_start <= 2,
                "one cycle applied {} segments",
                now - at_last_start
            );
            at_last_start = now;
        }
        if now > 0 && !c_edited {
            c.write("d.md", "d.md\n", T0);
            c.sync();
            c_edited = true;
        }
        d_while_catching_up |= now < 70 && b.read("d.md").is_some();
        report.settled
    });
    let last = cursor(&b, a_stream) - at_last_start;
    assert!(last <= 2, "one cycle applied {last} segments");
    assert!(d_while_catching_up, "a new change arrives between slices");
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(b.tree(), c.tree());
}

#[test]
fn a_catch_up_cycle_leaves_parked_blobs_parked() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let mut x = published(&remote, "hw-x", "w.md");
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    x.write("x.md", "x.md\n", T0);
    x.sync();
    let key = object_key("x.md\n");
    remote.remove(&key);

    // A requested cycle hands the far stream over, its listing held, and x.md parks.
    remote.hold("list:");
    let mut work = Work::all();
    wait_until(|| {
        b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        b.engine
            .pending()
            .expect("the pending rows")
            .iter()
            .any(|row| row.path == "x.md" && row.kind == PendingKind::MissingObject)
    });
    upload(&remote, &key, b"x.md\n");

    // Only cycles the catch-up starts run now: none retries x.md.
    remote.release("list:");
    let quiet = Work {
        discover: false,
        ..Work::all()
    };
    wait_until(|| b.engine.step(&quiet).expect("a step").settled);
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(
        b.read("x.md"),
        None,
        "a catch-up's cycles leave a parked blob parked"
    );

    b.sync();
    assert_eq!(
        b.read("x.md").as_deref(),
        Some("x.md\n"),
        "a requested cycle retries it"
    );
}

/// A regression guard for the restart risk of slices (M7.6 B9), not a red
/// test: a catch-up lives in memory only, so a restart costs its listing and
/// nothing else, since the head stays unconsumed and the cursor is durable.
#[test]
fn a_runner_restarted_mid_catch_up_loses_nothing() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    b.engine.set_test_hooks(Hooks {
        catch_up_slice: Some(2),
        ..Hooks::default()
    });
    let mut work = Work::all();
    wait_until(|| {
        b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        cursor(&b, a_stream) >= 4
    });
    let before = cursor(&b, a_stream);

    remote.hold("list:");
    b.reopen(Box::new(remote.clone()));
    let label = format!("the listing of logs/{a_stream}/");
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        assert!(cursor(&b, a_stream) >= before, "a cursor never goes back");
        report
            .transfers
            .iter()
            .any(|transfer| transfer.label == label)
    });

    remote.release("list:");
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(b.tree(), a.tree());
}

#[test]
fn a_failed_slice_lists_again_from_the_cursor() {
    let remote = MemoryRemote::new();
    let (recording, gets) = Recording::new(Box::new(remote.clone()));
    let mut b = Replica::new(Box::new(recording), workspace(1), "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    b.engine.set_test_hooks(Hooks {
        catch_up_slice: Some(2),
        ..Hooks::default()
    });
    let mut work = Work::all();
    wait_until(|| {
        b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        cursor(&b, a_stream) >= 2
    });

    let logs = format!("logs/{a_stream}/");
    remote.fail_jobs(&logs, 1);
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty(), "{:?}", errors.step);
    assert_eq!(errors.discover.len(), 1, "{:?}", errors.discover);
    assert!(
        cursor(&b, a_stream) < 70,
        "a failed slice drops its catch-up, and the pass settles"
    );

    // Once the stream's wait after the failure passes (5 s, slice review
    // A1), the next requested cycle hands it over again from its cursor.
    b.clock.advance(5_000);
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(
        gets.under(&logs),
        71,
        "every segment fetched once, and the failed one once more"
    );
}
