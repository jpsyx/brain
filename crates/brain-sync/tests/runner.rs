//! The runner, durable requests and the client (plan unit M4.2, contract
//! 5.10, design 4.7). Each runner runs on a thread on a `MemoryRemote`, with
//! a 5 ms tick, a 20 ms debounce and a 300 ms idle exit. Every wait is for a
//! condition, with the 30 s liveness limit; nothing asserts on elapsed time.

mod support;

use std::fs;
use std::time::Instant;

use brain_sync::client::{
    self, RequestArgs, RequestKind, RequestOutcome, ensure_runner, hold_open, stop_runner,
};
use brain_sync::runner::{ExitReason, RunOptions, owner, try_lock};
use brain_sync::testing::{CrashPoint, Hooks, MemoryRemote, file};
use brain_sync::{Clock, SystemClock};
use support::replica::{LIVENESS, Replica, T0, wait_until, workspace};
use support::runner::{Space, object_key, options};

fn publish() -> RequestArgs {
    RequestArgs::default()
}

#[test]
fn a_hinted_edit_is_published_while_a_long_pass_holds_a_transfer() {
    let remote = MemoryRemote::new();
    let mut space = Space::new();
    space.config.large_threshold = 1024;
    let mut other = Replica::new(Box::new(remote.clone()), workspace(4), "hw-other");
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    let big = "a line of a large file\n".repeat(100);
    remote.hold(&object_key(&big));
    space.write("big.bin", &big);
    let first = space.enqueue(RequestKind::Publish, &publish());
    wait_until(|| !space.board().transfers().unwrap().is_empty());

    space.write("small.md", "small\n");
    running.hint(&["small.md"]);

    wait_until(|| {
        other.sync();
        other.read("small.md").is_some()
    });
    assert!(!space.done(first), "the held upload is still running");
    remote.release(&object_key(&big));
    space.wait_done(first);
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

#[test]
fn a_request_made_while_the_runner_exits_is_served() {
    for _ in 0..10 {
        let remote = MemoryRemote::new();
        let space = Space::new();
        let board = space.board();
        let first = space.start(&remote);
        // Catch the runner as close to its exit as possible: once it marks
        // itself exiting, or once it is gone.
        let deadline = Instant::now() + LIVENESS;
        while !board.status_values().unwrap().contains_key("exiting") && !first.thread.is_finished()
        {
            assert!(Instant::now() < deadline, "the runner never went idle");
        }

        let id = space.enqueue(RequestKind::Sync, &RequestArgs::default());
        let mut started = Vec::new();
        ensure_runner(space.state(), &mut || {
            started.push(space.start(&remote));
            Ok(())
        })
        .unwrap();

        space.wait_done(id);
        first.join().unwrap();
        for running in started {
            running.join().unwrap();
        }
    }
}

#[test]
fn a_request_is_served_by_a_live_runner() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();

    space.write("a.md", "served\n");
    let id = space.enqueue(RequestKind::Sync, &RequestArgs::default());
    let outcome = client::wait(space.state(), id, LIVENESS, &mut |_| {}).unwrap();

    assert_eq!(outcome, RequestOutcome::Done);
    assert!(remote.object(&object_key("served\n")).is_some());
    running
        .stop
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(running.join().unwrap(), ExitReason::Signal);
}

#[test]
fn a_client_that_finds_no_runner_starts_one() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let mut started = Vec::new();
    let mut spawn = || {
        started.push(space.start(&remote));
        Ok(())
    };

    assert!(ensure_runner(space.state(), &mut spawn).unwrap());
    assert!(!ensure_runner(space.state(), &mut spawn).unwrap());
    assert_eq!(started.len(), 1);

    stop_runner(space.state(), LIVENESS).unwrap();
    for running in started {
        assert_eq!(running.join().unwrap(), ExitReason::Stopped);
    }
}

#[test]
fn two_runners_cannot_hold_the_lock() {
    let space = Space::new();
    let first = try_lock(space.state(), "1.0.0").unwrap();
    assert!(first.is_some());
    assert!(try_lock(space.state(), "1.0.0").unwrap().is_none());
    drop(first);
    assert!(try_lock(space.state(), "1.0.0").unwrap().is_some());
}

#[test]
fn the_lock_file_names_the_running_process() {
    let space = Space::new();
    assert!(owner(space.state()).unwrap().is_none());
    let before = SystemClock.now_ms();
    let lock = try_lock(space.state(), "9.8.7").unwrap().unwrap();

    let info = owner(space.state()).unwrap().expect("the lock is held");
    assert_eq!(info.pid, std::process::id());
    assert_eq!(info.version, "9.8.7");
    assert!(info.started_ms >= before);
    drop(lock);
    assert!(owner(space.state()).unwrap().is_none());
}

#[test]
fn a_hint_publishes_after_the_debounce() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();

    space.write("notes/hinted.md", "hinted\n");
    running.hint(&["notes/hinted.md"]);

    wait_until(|| remote.object(&object_key("hinted\n")).is_some());
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

#[test]
fn a_change_with_no_hint_is_found_by_the_reconcile() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start_with(
        space.engine(&remote),
        RunOptions {
            reconcile_every: std::time::Duration::from_millis(50),
            ..options()
        },
    );
    space.wait_settled();

    space.write("dropped.md", "no event\n");

    wait_until(|| remote.object(&object_key("no event\n")).is_some());
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

#[test]
fn requests_made_during_a_pass_coalesce() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    let before = space.attempts().len();

    remote.hold("objects/");
    space.write("big.md", "held\n");
    let first = space.enqueue(RequestKind::Publish, &publish());
    wait_until(|| !space.board().transfers().unwrap().is_empty());
    let later: Vec<_> = (0..5)
        .map(|_| space.enqueue(RequestKind::Publish, &publish()))
        .collect();
    remote.release("objects/");

    space.wait_done(first);
    for id in &later {
        space.wait_done(*id);
    }
    let passes = space.attempts()[before..]
        .iter()
        .filter(|attempt| attempt.phase == "pass" && attempt.outcome.as_deref() == Some("done"))
        .count();
    assert!(passes <= 2, "{passes} passes served six requests");
    let done = |id: client::RequestId| space.board().request(id.0).unwrap().unwrap().done;
    for id in &later {
        assert!(
            done(*id) > done(first),
            "a request made during a pass is served by a later one"
        );
    }
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

#[test]
fn an_idle_poll_is_one_list_call_and_no_download() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    wait_until(|| space.status("last_check").is_some());
    let checked = space.status("last_check");
    let before = remote.counts();

    wait_until(|| space.status("last_check") != checked);
    let after = remote.counts();

    assert_eq!(after.lists - before.lists, 1, "{before:?} then {after:?}");
    assert_eq!(after.gets, before.gets);
    assert_eq!(after.puts, before.puts);
    let polls: Vec<_> = client::attempts(space.state())
        .unwrap()
        .into_iter()
        .filter(|attempt| attempt.phase == "poll" && attempt.outcome.as_deref() == Some("done"))
        .collect();
    let poll = polls.last().expect("a recorded idle poll attempt");
    let detail = poll.detail_counts().expect("attempt detail JSON");
    assert_eq!(detail.calls, 1, "{detail:?}");
    assert_eq!(detail.downloads, 0, "{detail:?}");
    assert_eq!(detail.discovered, 0, "{detail:?}");
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

#[test]
fn a_joined_small_edit_during_a_held_upload_records_a_publish_attempt() {
    let remote = MemoryRemote::new();
    let mut space = Space::new();
    space.config.large_threshold = 32;
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();

    let large_body = "x".repeat(64);
    let held_key = object_key(&large_body);
    remote.hold(&held_key);
    space.write("large.bin", &large_body);
    let _large = space.enqueue(RequestKind::Publish, &publish());
    wait_until(|| !space.board().transfers().unwrap().is_empty());

    let before = client::attempts(space.state()).unwrap().len();
    space.write("small.md", "small-edit\n");
    running.hint(&["small.md"]);

    wait_until(|| {
        client::attempts(space.state())
            .unwrap()
            .into_iter()
            .skip(before)
            .any(|attempt| {
                attempt.phase == "publish"
                    && attempt.outcome.as_deref() == Some("done")
                    && attempt
                        .detail_counts()
                        .is_some_and(|detail| detail.published >= 1)
            })
    });
    assert!(
        remote.object(&object_key("small-edit\n")).is_some(),
        "the small edit published while the held upload stayed in flight"
    );
    remote.release(&held_key);
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

#[test]
fn a_discover_request_runs_during_a_held_upload() {
    let remote = MemoryRemote::new();
    let mut space = Space::new();
    space.config.large_threshold = 32;
    let mut other = Replica::new(Box::new(remote.clone()), workspace(4), "hw-other");
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    other.sync();

    let large_body = "x".repeat(64);
    let held_key = object_key(&large_body);
    remote.hold(&held_key);
    space.write("large.bin", &large_body);
    let _large = space.enqueue(RequestKind::Publish, &publish());
    wait_until(|| !space.board().transfers().unwrap().is_empty());

    let checked_before = client::status(space.state()).unwrap().last_check_ms;
    other.write("incoming.md", "arrived during upload\n", T0 + 10_000);
    other.sync();
    let _discover = space.enqueue(RequestKind::Discover, &RequestArgs::default());

    wait_until(|| {
        client::status(space.state()).unwrap().last_check_ms != checked_before
            && std::fs::read_to_string(space.path("incoming.md"))
                .ok()
                .as_deref()
                == Some("arrived during upload\n")
    });
    assert!(
        !space.board().transfers().unwrap().is_empty(),
        "the large upload is still held in flight"
    );
    remote.release(&held_key);
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

#[test]
fn the_runner_exits_when_idle_with_no_frontend() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let running = space.start(&remote);

    assert_eq!(running.join().unwrap(), ExitReason::Idle);
    assert!(owner(space.state()).unwrap().is_none());
}

#[test]
fn a_live_frontend_keeps_the_runner_alive_and_a_dead_one_expires() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let lease = hold_open(space.state()).unwrap();
    // A frontend whose process died a minute ago.
    space
        .board()
        .heartbeat(999_999, SystemClock.now_ms() - 60_000)
        .unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    // A poll comes 5 s after the frontend appeared, well past the idle exit.
    wait_until(|| space.status("last_check").is_some());
    let checked = space.status("last_check");
    wait_until(|| space.status("last_check") != checked);
    assert!(!running.thread.is_finished());

    drop(lease);
    assert_eq!(running.join().unwrap(), ExitReason::Idle);
}

#[test]
fn a_stop_request_ends_the_runner_during_a_held_transfer() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    remote.hold("objects/");
    space.write("big.md", "never lands\n");
    space.enqueue(RequestKind::Publish, &publish());
    wait_until(|| !space.board().transfers().unwrap().is_empty());

    let stop = space.enqueue(RequestKind::Stop, &RequestArgs::default());

    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
    assert!(space.done(stop));
    assert!(remote.object(&object_key("never lands\n")).is_none());
    remote.release("objects/");
}

#[test]
fn stop_runner_returns_once_the_lock_is_free() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    wait_until(|| owner(space.state()).unwrap().is_some());

    stop_runner(space.state(), LIVENESS).unwrap();

    assert!(owner(space.state()).unwrap().is_none());
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
    // With no runner it returns at once.
    stop_runner(space.state(), LIVENESS).unwrap();
}

#[test]
fn a_failed_pass_is_retried_until_it_succeeds() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    let before = space.attempts().len();

    space.write("retried.md", "retried\n");
    remote.fail_next(3);
    let id = space.enqueue(RequestKind::Sync, &RequestArgs::default());

    space.wait_done(id);
    let row = space.board().request(id.0).unwrap().unwrap();
    assert_eq!(row.outcome.as_deref(), Some("done"));
    assert!(remote.object(&object_key("retried\n")).is_some());
    let failed = space.attempts()[before..]
        .iter()
        .filter(|attempt| attempt.outcome.as_deref() == Some("failed"))
        .count();
    assert!(failed >= 1, "no failed attempt was recorded");
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

#[test]
fn wait_reports_the_failure_while_the_runner_keeps_retrying() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();

    space.write("later.md", "later\n");
    remote.fail_next(u32::MAX);
    let id = space.enqueue(RequestKind::Sync, &RequestArgs::default());

    let outcome = client::wait(space.state(), id, LIVENESS, &mut |_| {}).unwrap();
    let RequestOutcome::Failed(text) = outcome else {
        panic!("expected a failure, got {outcome:?}");
    };
    assert!(text.contains("injected failure"), "{text}");

    assert!(!running.thread.is_finished(), "the runner keeps retrying");
    remote.fail_next(0);
    space.wait_done(id);
    assert_eq!(
        client::wait(space.state(), id, LIVENESS, &mut |_| {}).unwrap(),
        RequestOutcome::Done
    );
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

#[test]
fn a_request_survives_a_runner_crash() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    space.write("crash.md", "survives\n");
    let id = space.enqueue(RequestKind::Sync, &RequestArgs::default());

    let crashed = space.start_hooked(
        &remote,
        Hooks {
            crash_at: Some(CrashPoint::AfterHeadPut),
            ..Hooks::default()
        },
    );
    let error = crashed.join().expect_err("the runner crashes");
    assert!(format!("{error:#}").contains("test crash"), "{error:#}");
    assert!(!space.done(id));
    assert!(owner(space.state()).unwrap().is_none());

    let running = space.start(&remote);
    space.wait_done(id);
    assert!(remote.object(&object_key("survives\n")).is_some());
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

#[test]
fn a_hinted_directory_is_walked_and_a_missing_one_is_checked_for_deletions() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let mut other = Replica::new(Box::new(remote.clone()), workspace(4), "hw-other");
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();

    space.write("dir/a.md", "a\n");
    space.write("dir/sub/b.md", "b\n");
    running.hint(&["dir"]);
    wait_until(|| {
        other.sync();
        other.tree().len() == 2
    });
    assert_eq!(other.read("dir/sub/b.md").as_deref(), Some("b\n"));

    fs::remove_dir_all(space.path("dir")).unwrap();
    running.hint(&["dir"]);
    wait_until(|| {
        other.sync();
        other.tree().is_empty()
    });
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

#[test]
fn a_dismiss_request_is_served_between_steps() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let mut engine = space.engine(&remote);
    let mut other = Replica::new(Box::new(remote.clone()), workspace(4), "hw-other");
    space.write("a.md", "common\n");
    engine
        .run_until_settled(&brain_sync::Work::all(), LIVENESS)
        .unwrap();
    other.sync();
    space.write("a.md", "mine\n");
    other.write("a.md", "theirs\n", T0);
    engine
        .run_until_settled(&brain_sync::Work::all(), LIVENESS)
        .unwrap();
    other.sync();
    engine
        .run_until_settled(&brain_sync::Work::all(), LIVENESS)
        .unwrap();
    assert_eq!(engine.conflicts().unwrap().len(), 1);

    let _lease = hold_open(space.state()).unwrap();
    let running = space.start_with(engine, options());
    let id = space.enqueue(
        RequestKind::Dismiss,
        &RequestArgs {
            target: Some(file("a.md")),
            ..RequestArgs::default()
        },
    );
    space.wait_done(id);
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);

    assert_eq!(space.engine(&remote).conflicts().unwrap().len(), 0);
}
