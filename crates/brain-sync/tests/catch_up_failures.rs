//! A catch-up that fails after first contact (M7.6 B9, review I1). The
//! runner reads `discover_error` as "a cycle ended without consuming every
//! stream" and `checked` as "a cycle consumed them all", backing its polls
//! off on the first and resetting them on the second. So a catch-up's
//! failure is reported with the end of a cycle, never in the middle of one,
//! and its stream waits longer after each failure before it is listed again,
//! with no cycle completing meanwhile. A slice whose segments keep failing
//! waits the same way (slice review A1), and so does a catch-up that finds
//! its stream unreadable, without a failure (whole-spec review I-A). The
//! engine's own slice cycles do not report a waiting stream again, and a
//! pass offline between two slices settles with the error (minor 2, I-B).
//! Tests wait for conditions, never for time.

mod support;

use brain_sync::ledger::PendingKind;
use brain_sync::testing::{Hooks, MemoryRemote};
use brain_sync::{StepReport, StreamId, Work};
use support::lagging::{cursor, far_ahead, listing_label, published, quiet, replica};
use support::replica::{Replica, T0, wait_until};

/// Steps, starting with `first`, until a discover cycle ends. Returns that
/// step's report and whether the listing labelled `label` ran meanwhile.
fn until_a_cycle_ends(reader: &mut Replica, first: Work, label: &str) -> (StepReport, bool) {
    let mut work = first;
    let mut listed = false;
    let mut ended = None;
    wait_until(|| {
        let report = reader.engine.step(&work).expect("a step");
        work = quiet();
        listed |= report
            .transfers
            .iter()
            .any(|transfer| transfer.label == label);
        let end = report.checked || report.discover_error.is_some();
        if end {
            ended = Some(report);
        }
        end
    });
    (ended.expect("a cycle ended"), listed)
}

#[test]
fn a_catch_up_that_fails_during_a_cycle_is_reported_when_that_cycle_ends() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let mut c = published(&remote, "hw-c", "c.md");
    let (a_stream, c_stream) = (a.engine.ledger().stream(), c.engine.ledger().stream());
    let label = listing_label(a_stream);
    remote.hold("list:");
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = quiet();
        report
            .transfers
            .iter()
            .any(|transfer| transfer.label == label)
            && b.read("c.md").is_some()
    });

    // A new cycle waits on c's next segment while a's listing runs.
    c.write("d.md", "d.md\n", T0);
    c.sync();
    let segments = format!("logs/{c_stream}/");
    remote.hold(&segments);
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = quiet();
        report
            .transfers
            .iter()
            .any(|transfer| transfer.label.starts_with(&segments))
    });

    remote.fail_jobs("list:", 1);
    remote.release("list:");
    wait_until(|| {
        let report = b.engine.step(&quiet()).expect("a step");
        assert_eq!(report.discover_error, None, "never reported mid-cycle");
        assert!(!report.checked, "the cycle still waits on c's segment");
        !report
            .transfers
            .iter()
            .any(|transfer| transfer.label == label)
    });

    remote.release(&segments);
    let (report, _) = until_a_cycle_ends(&mut b, quiet(), &label);
    assert!(
        !report.checked,
        "a cycle that carries a failed catch-up does not complete"
    );
    let error = report
        .discover_error
        .expect("the cycle reports the failure");
    assert!(error.contains(&a_stream.to_string()), "{error}");
    assert!(
        !error.contains("discover stopped"),
        "the catch-up is no stream the cycle stopped: {error}"
    );
    wait_until(|| {
        b.engine.step(&quiet()).expect("a step");
        b.read("d.md").is_some()
    });
    assert_eq!(cursor(&b, a_stream), 0);
}

#[test]
fn a_catch_up_that_keeps_failing_waits_longer_each_time_and_no_cycle_completes_meanwhile() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    let label = listing_label(a_stream);
    remote.fail_jobs("list:", u32::MAX);
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = quiet();
        report.discover_error.is_some()
    });

    for failures in 1..=8_u32 {
        let wait = (5_000_i64 << (failures - 1)).min(300_000);
        b.clock.advance(wait - 1);
        let (report, listed) = until_a_cycle_ends(&mut b, Work::all(), &label);
        assert!(
            !listed,
            "after failure {failures} the log is listed again before {wait} ms"
        );
        assert!(
            !report.checked,
            "after failure {failures} a cycle completed while the stream waits"
        );
        let error = report
            .discover_error
            .expect("the waiting stream fails the cycle");
        assert!(error.contains(&a_stream.to_string()), "{error}");

        b.clock.advance(1);
        let mut work = Work::all();
        let mut listed = false;
        wait_until(|| {
            let report = b.engine.step(&work).expect("a step");
            work = quiet();
            listed |= report
                .transfers
                .iter()
                .any(|transfer| transfer.label == label);
            listed && report.discover_error.is_some()
        });
    }
    assert_eq!(cursor(&b, a_stream), 0);
}

#[test]
fn a_catch_up_failure_is_reported_while_heads_cannot_be_listed() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    let label = listing_label(a_stream);
    remote.hold("list:");
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = quiet();
        report
            .transfers
            .iter()
            .any(|transfer| transfer.label == label)
    });

    remote.fail_lists("heads", u32::MAX);
    remote.fail_jobs("list:", 1);
    remote.release("list:");
    let mut errors = Vec::new();
    wait_until(|| {
        let report = b.engine.step(&quiet()).expect("a step");
        errors.extend(report.discover_error);
        report.settled
    });
    assert!(
        errors
            .iter()
            .any(|error| error.contains(&a_stream.to_string())),
        "the pass settles only once the failure is reported: {errors:?}"
    );
}

#[test]
fn a_slice_that_keeps_failing_waits_longer_each_time_before_its_log_is_listed_again() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    let label = listing_label(a_stream);
    b.engine.set_test_hooks(Hooks {
        catch_up_slice: Some(2),
        ..Hooks::default()
    });
    let mut work = Work::all();
    wait_until(|| {
        b.engine.step(&work).expect("a step");
        work = quiet();
        cursor(&b, a_stream) >= 2
    });

    // Every later segment of a's fails to download, so each slice fails.
    remote.fail_jobs(&format!("logs/{a_stream}/"), u32::MAX);
    wait_until(|| {
        b.engine
            .step(&quiet())
            .expect("a step")
            .discover_error
            .is_some()
    });

    for failures in 1..=3_u32 {
        let wait = 5_000_i64 << (failures - 1);
        b.clock.advance(wait - 1);
        let (report, listed) = until_a_cycle_ends(&mut b, Work::all(), &label);
        assert!(
            !listed,
            "after failed slice {failures} the log is listed again before {wait} ms"
        );
        assert!(
            !report.checked,
            "after failed slice {failures} a cycle completed while the stream waits"
        );
        let error = report
            .discover_error
            .expect("the waiting stream fails the cycle");
        assert!(error.contains(&a_stream.to_string()), "{error}");

        // Then it is handed over again from its cursor, and its next slice fails.
        b.clock.advance(1);
        let mut work = Work::all();
        let mut listed = false;
        wait_until(|| {
            let report = b.engine.step(&work).expect("a step");
            work = quiet();
            listed |= report
                .transfers
                .iter()
                .any(|transfer| transfer.label == label);
            listed && report.discover_error.is_some()
        });
    }
    assert_eq!(cursor(&b, a_stream), 2);
}

/// `stream` has its `unreadable_revision` row.
fn unreadable(reader: &Replica, stream: StreamId) -> bool {
    reader
        .engine
        .pending()
        .expect("the pending rows")
        .iter()
        .any(|row| row.path == stream.to_string() && row.kind == PendingKind::UnreadableRevision)
}

#[test]
fn a_catch_up_that_ends_unreadable_waits_longer_each_time_before_its_log_is_listed_again() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    let label = listing_label(a_stream);
    let mut segments: Vec<String> = remote
        .keys()
        .into_iter()
        .filter(|key| key.starts_with(&format!("logs/{a_stream}/")))
        .collect();
    segments.sort();
    remote.remove(&segments[0]);
    let mut work = Work::all();
    wait_until(|| {
        b.engine.step(&work).expect("a step");
        work = quiet();
        unreadable(&b, a_stream)
    });

    for outcome in 1..=3_u32 {
        let wait = 5_000_i64 << (outcome - 1);
        b.clock.advance(wait - 1);
        let (report, listed) = until_a_cycle_ends(&mut b, Work::all(), &label);
        assert!(
            !listed,
            "after unreadable listing {outcome} the log is listed again before {wait} ms"
        );
        assert!(report.checked, "an unreadable stream ends no cycle early");
        assert_eq!(report.discover_error, None, "a pending row, not a failure");
        assert!(unreadable(&b, a_stream));

        // Then it is listed again, and is unreadable again.
        b.clock.advance(1);
        let mut work = Work::all();
        let mut listed = false;
        wait_until(|| {
            let report = b.engine.step(&work).expect("a step");
            work = quiet();
            listed |= report
                .transfers
                .iter()
                .any(|transfer| transfer.label == label);
            listed && report.settled
        });
    }
    assert!(unreadable(&b, a_stream));
    assert_eq!(cursor(&b, a_stream), 0);
}

#[test]
fn a_pass_settles_with_the_error_while_heads_cannot_be_listed_between_slices() {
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
        work = quiet();
        cursor(&b, a_stream) >= 2
    });

    // Offline between two slices: every cycle's heads/ listing fails.
    remote.fail_lists("heads", u32::MAX);
    let mut errors = Vec::new();
    wait_until(|| {
        let report = b.engine.step(&quiet()).expect("a step");
        errors.extend(report.discover_error);
        report.settled
    });
    assert_eq!(errors.len(), 1, "reported once: {errors:?}");
    assert!(cursor(&b, a_stream) < 70, "the catch-up waits for heads/");

    // Back online, the catch-up goes on by itself once heads/ may be listed.
    remote.fail_lists("heads", 0);
    b.clock.advance(1_000);
    wait_until(|| {
        b.engine.step(&quiet()).expect("a step");
        cursor(&b, a_stream) == 70
    });
}

#[test]
fn slice_cycles_do_not_report_again_a_stream_that_waits_after_a_failure() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let x = far_ahead(&remote, "hw-x");
    // Seventy segments of its own: x's files would be no change to y.
    let mut y = replica(&remote, "hw-y");
    for n in 0..70 {
        y.write(&format!("y{n:02}.md"), &format!("y{n}\n"), T0);
        y.sync();
    }
    let (x_stream, y_stream) = (x.engine.ledger().stream(), y.engine.ledger().stream());
    b.engine.set_test_hooks(Hooks {
        catch_up_slice: Some(2),
        ..Hooks::default()
    });
    remote.fail_lists(&format!("logs/{x_stream}"), u32::MAX);
    let mut errors = Vec::new();
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = quiet();
        errors.extend(report.discover_error);
        cursor(&b, y_stream) == 70 && report.settled
    });
    assert_eq!(errors.len(), 1, "x's failure is reported once: {errors:?}");
    assert!(errors[0].contains(&x_stream.to_string()), "{errors:?}");
    assert_eq!(cursor(&b, x_stream), 0);
}
