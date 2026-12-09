//! The read-only status model (plan unit M4.3, contract 5.10, design 4.10).
//! Runners run on a thread on a `MemoryRemote` with the runner tests'
//! timing. Phases are observed with holds on the remote and a gated capture.
//! Every wait is for a condition, with the 30 s liveness limit; nothing
//! asserts on elapsed time.

mod support;

use std::fs;
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Duration;

use brain_sync::client::{self, Phase, RequestArgs, RequestKind, Status, hold_open, stop_runner};
use brain_sync::runner::{ExitReason, RunOptions, owner, try_lock};
use brain_sync::testing::{CrashPoint, Hooks, MemoryRemote, file};
use brain_sync::{Clock, SystemClock};
use support::replica::{LIVENESS, Replica, T0, wait_until, workspace};
use support::runner::{Space, object_key, options};

fn status(space: &Space) -> Status {
    client::status(space.state()).expect("read the status")
}

/// Waits until the status matches `phase`.
fn wait_phase(space: &Space, phase: fn(&Phase) -> bool) -> Status {
    let mut seen = None;
    wait_until(|| {
        let now = status(space);
        let found = phase(&now.phase);
        seen = Some(now);
        found
    });
    seen.expect("a status was read")
}

fn stop(space: &Space, running: support::runner::Running) {
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

#[test]
fn status_of_an_unprepared_workspace_creates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("state");

    let unprepared = client::status(&missing).unwrap();

    assert!(!unprepared.prepared);
    assert_eq!(unprepared.phase, Phase::Stopped);
    assert!(unprepared.runner.is_none());
    assert!(!missing.exists(), "status created the state directory");

    fs::create_dir(&missing).unwrap();
    assert!(!client::status(&missing).unwrap().prepared);
    assert_eq!(fs::read_dir(&missing).unwrap().count(), 0);
}

#[test]
fn status_never_starts_a_runner() {
    let space = Space::new();
    drop(space.engine(&MemoryRemote::new()));
    let id = space.enqueue(RequestKind::Sync, &RequestArgs::default());

    let read = status(&space);

    assert!(read.prepared);
    assert_eq!(read.protocol, brain_sync::PROTOCOL);
    assert_eq!(read.phase, Phase::Stopped);
    assert!(read.runner.is_none());
    assert!(owner(space.state()).unwrap().is_none());
    assert!(!space.done(id));

    // A status read while a runner holds the lock leaves the lock to it.
    let lock = try_lock(space.state(), "1.2.3").unwrap().unwrap();
    let held = status(&space);
    assert_eq!(held.runner.as_ref(), Some(lock.info()));
    assert_eq!(held.phase, Phase::Idle);
    assert!(try_lock(space.state(), "1.2.3").unwrap().is_none());
    drop(lock);
}

#[test]
fn status_shows_each_phase_and_then_idle() {
    let remote = MemoryRemote::new();
    let mut other = Replica::new(Box::new(remote.clone()), workspace(4), "hw-other");
    other.write("b.md", "theirs\n", T0);
    other.sync();
    remote.hold("logs/");
    remote.hold(&object_key("theirs\n"));
    let (entered, in_capture) = mpsc::channel();
    let (release, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let hooks = Hooks {
        after_clone: Some(Box::new(move |path| {
            if path.ends_with("a.md") {
                entered.send(()).ok();
                gate.lock().unwrap().recv().ok();
            }
        })),
        ..Hooks::default()
    };
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    space.enqueue(RequestKind::Discover, &RequestArgs::default());
    let running = space.start_hooked(&remote, hooks);

    wait_phase(&space, |phase| *phase == Phase::Discovering);
    remote.release("logs/");
    wait_phase(&space, |phase| *phase == Phase::Applying);
    remote.release(&object_key("theirs\n"));
    wait_phase(&space, |phase| *phase == Phase::Idle);
    assert!(space.path("b.md").exists());

    remote.hold(&object_key("mine\n"));
    space.write("a.md", "mine\n");
    let id = space.enqueue(RequestKind::Publish, &RequestArgs::default());
    in_capture.recv_timeout(LIVENESS).unwrap();
    wait_phase(&space, |phase| *phase == Phase::Capturing);
    release.send(()).unwrap();
    wait_phase(&space, |phase| *phase == Phase::Publishing);
    remote.release(&object_key("mine\n"));
    space.wait_done(id);
    wait_phase(&space, |phase| *phase == Phase::Idle);
    stop(&space, running);
}

#[test]
fn status_reports_backoff_with_the_error() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    remote.fail_next(1_000);
    let before = SystemClock.now_ms();
    let options = RunOptions {
        retry: Duration::from_secs(60),
        ..options()
    };

    let running = space.start_with(space.engine(&remote), options);

    let read = wait_phase(&space, |phase| matches!(phase, Phase::Backoff { .. }));
    let Phase::Backoff { until_ms, error } = read.phase else {
        unreachable!("waited for a backoff");
    };
    assert!(error.contains("injected failure"), "{error}");
    assert!(until_ms > before, "the retry is due after the failure");
    remote.fail_next(0);
    stop(&space, running);
}

#[test]
fn the_last_check_survives_a_runner_that_has_not_checked_yet() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let first = space.start(&remote);
    space.wait_settled();
    stop(&space, first);
    let checked = status(&space).last_check_ms;
    assert!(checked.is_some());

    remote.fail_next(1_000);
    let options = RunOptions {
        retry: Duration::from_secs(60),
        ..options()
    };
    let second = space.start_with(space.engine(&remote), options);
    wait_phase(&space, |phase| matches!(phase, Phase::Backoff { .. }));

    assert_eq!(status(&space).last_check_ms, checked);
    remote.fail_next(0);
    stop(&space, second);
}

#[test]
fn status_is_stopped_when_no_runner_holds_the_lock() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let hooks = Hooks {
        crash_at: Some(CrashPoint::AfterLocalRevision),
        ..Hooks::default()
    };
    let running = space.start_hooked(&remote, hooks);
    space.wait_settled();
    space.write("a.md", "lost runner\n");
    space.enqueue(RequestKind::Publish, &RequestArgs::default());

    assert!(running.join().is_err(), "the runner crashed");

    assert_ne!(space.status("phase").as_deref(), Some("stopped"));
    let read = status(&space);
    assert_eq!(read.phase, Phase::Stopped);
    assert!(read.runner.is_none());
    assert_eq!(read.transfers.len(), 0);
    assert_eq!(read.outbox, 1, "the crashed capture's revision waits");
}

#[test]
fn apply_generation_rises_only_when_something_was_installed() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    let start = status(&space).apply_generation;

    space.write("a.md", "local\n");
    space.wait_done(space.enqueue(RequestKind::Sync, &RequestArgs::default()));
    assert_eq!(
        status(&space).apply_generation,
        start,
        "a capture installs nothing"
    );

    let mut other = Replica::new(Box::new(remote), workspace(4), "hw-other");
    other.write("c.md", "one\n", T0);
    other.write("d.md", "two\n", T0);
    other.sync();
    space.wait_done(space.enqueue(RequestKind::Discover, &RequestArgs::default()));
    assert!(space.path("c.md").exists() && space.path("d.md").exists());
    assert_eq!(status(&space).apply_generation, start + 1);

    space.wait_done(space.enqueue(RequestKind::Discover, &RequestArgs::default()));
    assert_eq!(status(&space).apply_generation, start + 1);
    stop(&space, running);
}

#[test]
fn a_remote_install_during_a_held_upload_raises_the_apply_generation() {
    let remote = MemoryRemote::new();
    let mut space = Space::new();
    space.config.large_threshold = 1024;
    let mut other = Replica::new(Box::new(remote.clone()), workspace(4), "hw-other");
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    let start = status(&space).apply_generation;
    let big = "a line of a large file\n".repeat(100);
    remote.hold(&object_key(&big));
    space.write("big.bin", &big);
    let first = space.enqueue(RequestKind::Publish, &RequestArgs::default());
    wait_until(|| !status(&space).transfers.is_empty());

    other.write("c.md", "theirs\n", T0);
    other.sync();

    // A poll during the pass installs it; Brain reloads on the generation.
    wait_until(|| status(&space).apply_generation > start);
    assert!(space.path("c.md").exists());
    assert!(!space.done(first), "the upload is still held");
    remote.release(&object_key(&big));
    space.wait_done(first);
    stop(&space, running);
}

#[test]
fn a_held_transfer_shows_its_progress() {
    let remote = MemoryRemote::new();
    let mut space = Space::new();
    space.config.large_threshold = 1024;
    let big = "a line of a large file\n".repeat(100);
    remote.hold(&object_key(&big));
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();

    space.write("big.bin", &big);
    let id = space.enqueue(RequestKind::Publish, &RequestArgs::default());

    // The phase and the transfers are written in one transaction.
    let read = wait_phase(&space, |phase| *phase == Phase::Publishing);
    assert_eq!(read.transfers.len(), 1);
    let transfer = &read.transfers[0];
    assert!(transfer.upload);
    assert_eq!(transfer.label, "big.bin");
    assert_eq!(transfer.total, Some(big.len() as u64));
    assert_eq!(read.outbox, 1);
    remote.release(&object_key(&big));
    space.wait_done(id);
    wait_until(|| status(&space).transfers.is_empty() && status(&space).outbox == 0);
    stop(&space, running);
}

#[test]
fn conflict_count_follows_restore_and_dismiss() {
    let remote = MemoryRemote::new();
    let mut other = Replica::new(Box::new(remote.clone()), workspace(4), "hw-other");
    other.sync();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    space.write("a.md", "mine a\n");
    space.write("b.md", "mine b\n");
    space.wait_done(space.enqueue(RequestKind::Publish, &RequestArgs::default()));
    other.write("a.md", "theirs a\n", T0);
    other.write("b.md", "theirs b\n", T0);
    other.sync();
    let conflicts = other.engine.conflicts().unwrap();
    assert_eq!(conflicts.len(), 2);
    assert_eq!(status(&space).conflicts, 0);

    space.enqueue(RequestKind::Discover, &RequestArgs::default());
    wait_until(|| status(&space).conflicts == 2);

    let restore = RequestArgs {
        target: Some(file("a.md")),
        revision: Some(conflicts[0].losers[0].rev),
        ..RequestArgs::default()
    };
    space.enqueue(RequestKind::Restore, &restore);
    wait_until(|| status(&space).conflicts == 1);
    let dismiss = RequestArgs {
        target: Some(file("b.md")),
        ..RequestArgs::default()
    };
    space.enqueue(RequestKind::Dismiss, &dismiss);
    wait_until(|| status(&space).conflicts == 0);
    stop(&space, running);
}
