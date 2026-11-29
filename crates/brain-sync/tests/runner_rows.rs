//! The runner's rows (plan unit M4.2 review): what is kept, what is pruned,
//! which `Stop` is meant for which runner, frontend leases, and `wait`; and
//! the M4 milestone review's loop fixes: a failing remote and an idle exit,
//! and captures between passes. On a `MemoryRemote`; every wait is for a
//! condition.

mod support;

use std::fs;

use std::time::Duration;

use brain_sync::client::{
    self, Phase, RequestArgs, RequestKind, RequestOutcome, Status, hold_open, stop_runner,
};
use brain_sync::runner::ExitReason;
use brain_sync::testing::MemoryRemote;
use brain_sync::{Clock, SystemClock};
use support::replica::{LIVENESS, Replica, T0, wait_until, workspace};
use support::runner::{Space, object_key};

const DAY_MS: i64 = 24 * 60 * 60 * 1_000;

#[test]
fn done_requests_older_than_a_day_are_pruned() {
    let space = Space::new();
    let now = SystemClock.now_ms();
    let mut board = space.board();
    let old = board
        .insert_request("sync", "{}", now - 2 * DAY_MS)
        .unwrap();
    let recent = board.insert_request("sync", "{}", now - DAY_MS).unwrap();
    board
        .finish_requests(&[old], now - DAY_MS - 60_000, "done")
        .unwrap();
    board
        .finish_requests(&[recent], now - DAY_MS + 60_000, "done")
        .unwrap();

    let running = space.start(&MemoryRemote::new());

    wait_until(|| board.request(old).unwrap().is_none());
    assert!(board.request(recent).unwrap().is_some());
    running.join().unwrap();
}

#[test]
fn attempts_keep_their_newest_200_rows() {
    let space = Space::new();
    let mut board = space.board();
    for n in 0..205 {
        board
            .record_attempt(n, n + 1, "pass", "done", None)
            .unwrap();
    }

    let attempts = board.attempts().unwrap();
    assert_eq!(attempts.len(), 200);
    assert_eq!(attempts[0].started, 5);
    assert_eq!(attempts[199].started, 204);
}

#[test]
fn a_stop_meant_for_another_runner_is_done_and_ignored() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let stale = space.enqueue(
        RequestKind::Stop,
        &RequestArgs {
            runner: Some(1),
            ..RequestArgs::default()
        },
    );

    let running = space.start(&remote);

    space.wait_done(stale);
    space.wait_settled();
    assert!(!running.thread.is_finished());
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(
        running.join().unwrap(),
        brain_sync::runner::ExitReason::Stopped
    );
}

#[test]
fn two_leases_in_one_process_share_a_row_until_both_drop() {
    let space = Space::new();
    let live = || {
        space
            .board()
            .live_frontends(SystemClock.now_ms() - 30_000)
            .unwrap()
    };
    let first = hold_open(space.state()).unwrap();
    let second = hold_open(space.state()).unwrap();
    assert_eq!(live(), 1);

    drop(first);
    assert_eq!(live(), 1, "the other lease still holds the runner open");
    drop(second);
    assert_eq!(live(), 0);
}

#[test]
fn wait_fails_clearly_when_no_runner_is_alive() {
    let space = Space::new();
    let id = space.enqueue(RequestKind::Sync, &RequestArgs::default());

    let outcome = client::wait(space.state(), id, LIVENESS, &mut |_| {}).unwrap();

    let RequestOutcome::Failed(text) = outcome else {
        panic!("expected a failure, got {outcome:?}");
    };
    assert!(text.contains("no sync runner"), "{text}");
}

/// M5.10: a runner process the caller started may take longer than the
/// 5 s orphan limit to reach the lock on a loaded machine. While the caller
/// says one is on its way, `wait` keeps following.
#[test]
fn wait_keeps_following_while_a_runner_is_starting() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let id = space.enqueue(RequestKind::Sync, &RequestArgs::default());
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let starting = {
        let asked = std::sync::Arc::clone(&asked);
        move || {
            asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            true
        }
    };
    let state = space.state().to_path_buf();
    let waiter = std::thread::spawn(move || {
        client::wait_starting(&state, id, LIVENESS, &starting, &mut |_| {}).unwrap()
    });
    // Sixty polls 100 ms apart are past the 5 s orphan limit.
    wait_until(|| asked.load(std::sync::atomic::Ordering::SeqCst) >= 60);

    let running = space.start(&remote);

    assert_eq!(waiter.join().unwrap(), RequestOutcome::Done);
    stop_runner(space.state(), LIVENESS).unwrap();
    running.join().unwrap();
}

#[test]
fn a_failing_remote_does_not_keep_an_idle_runner_without_a_frontend_alive() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    remote.fail_next(u32::MAX);
    wait_until(|| {
        space
            .attempts()
            .iter()
            .any(|attempt| attempt.phase == "poll" && attempt.outcome.as_deref() == Some("failed"))
    });

    drop(lease);

    let exit = running.join();
    remote.fail_next(0);
    assert_eq!(exit.unwrap(), ExitReason::Idle);
}

#[test]
fn an_unhinted_edit_met_by_a_remote_edit_is_captured_between_passes() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let mut other = Replica::new(Box::new(remote.clone()), workspace(4), "hw-other");
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    space.write("a.md", "base\n");
    space.wait_done(space.enqueue(RequestKind::Sync, &RequestArgs::default()));
    other.sync();
    assert_eq!(other.read("a.md").as_deref(), Some("base\n"));

    // A local edit the watcher missed: no hint and no request. Installing
    // the remote edit finds it, and the engine hints the path itself.
    space.write("a.md", "mine, unhinted\n");
    other.write("a.md", "theirs\n", T0 + 10_000_000);
    other.sync();

    wait_until(|| {
        let status = client::status(space.state()).unwrap();
        remote.object(&object_key("mine, unhinted\n")).is_some() && status.conflicts == 1
    });
    // Both replicas show the same winner, with the other edit a loser.
    wait_until(|| {
        other.sync();
        other.read("a.md") == fs::read_to_string(space.path("a.md")).ok()
    });
    assert_eq!(other.engine.conflicts().unwrap().len(), 1);
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}

/// A runner whose publish of `held.md` is held on the remote, and the
/// request waiting for it.
fn held_publish(remote: &MemoryRemote, space: &Space) -> client::RequestId {
    remote.hold(&object_key("held\n"));
    space.write("held.md", "held\n");
    space.enqueue(RequestKind::Publish, &RequestArgs::default())
}

#[test]
fn wait_times_out_while_the_request_waits() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    let id = held_publish(&remote, &space);
    wait_until(|| !space.board().transfers().unwrap().is_empty());

    let outcome = client::wait(space.state(), id, Duration::from_millis(100), &mut |_| {});

    assert_eq!(outcome.unwrap(), RequestOutcome::TimedOut);
    remote.release(&object_key("held\n"));
    space.wait_done(id);
    stop_runner(space.state(), LIVENESS).unwrap();
    running.join().unwrap();
}

#[test]
fn wait_calls_progress_each_time_the_status_changed() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    let id = held_publish(&remote, &space);
    let mut seen: Vec<Status> = Vec::new();

    let outcome = client::wait(space.state(), id, LIVENESS, &mut |status| {
        seen.push(status.clone());
        if status.phase == Phase::Publishing {
            remote.release(&object_key("held\n"));
        }
    });

    assert_eq!(outcome.unwrap(), RequestOutcome::Done);
    assert!(seen.iter().any(|status| status.phase == Phase::Publishing));
    assert!(
        seen.windows(2).all(|pair| pair[0] != pair[1]),
        "progress is called only for a changed status"
    );
    stop_runner(space.state(), LIVENESS).unwrap();
    running.join().unwrap();
}

#[test]
fn a_served_request_keeps_the_counts_of_its_own_pass() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);
    space.wait_settled();
    space.write("a.md", "served\n");
    let id = space.enqueue(RequestKind::Sync, &RequestArgs::default());
    space.wait_done(id);
    let passes = space
        .attempts()
        .iter()
        .filter(|attempt| attempt.phase == "pass")
        .count();

    // A later pass that publishes nothing overwrites `last_pass`.
    running.hint(&["missing.md"]);
    wait_until(|| {
        space
            .attempts()
            .iter()
            .filter(|attempt| attempt.phase == "pass")
            .count()
            > passes
    });

    let later = client::status(space.state()).unwrap().last_pass.unwrap();
    assert_eq!(later.published, 0);
    let own = client::served_counts(space.state(), id)
        .unwrap()
        .expect("the counts of the pass that served it");
    assert_eq!(own.published, 1);
    stop_runner(space.state(), LIVENESS).unwrap();
    running.join().unwrap();
}
