//! The runner's rows (plan unit M4.2 review): what is kept, what is pruned,
//! which `Stop` is meant for which runner, frontend leases, and `wait` with
//! no runner. On a `MemoryRemote`; every wait is for a condition.

mod support;

use brain_sync::client::{self, RequestArgs, RequestKind, RequestOutcome, hold_open, stop_runner};
use brain_sync::testing::MemoryRemote;
use brain_sync::{Clock, SystemClock};
use support::replica::{LIVENESS, wait_until};
use support::runner::Space;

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
