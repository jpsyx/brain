//! The zero-dependency `LogSink`: runner lifecycle and pass lines reach the
//! sink a host installs, the no-op sink stays silent, the election logs its
//! retries, and an oversized log file rotates before it grows without bound.

mod support;

use std::sync::{Arc, Mutex};

use brain_sync::client::{RequestArgs, RequestKind, hold_open, stop_runner};
use brain_sync::log::{RCD_LOG_MAX_BYTES, log_line, noop_sink, rotate_if_large};
use brain_sync::runner::{ExitReason, try_lock, try_lock_with_log};
use brain_sync::testing::MemoryRemote;
use support::replica::LIVENESS;
use support::runner::{Space, options};

fn capturing_sink() -> (brain_sync::log::LogSink, Arc<Mutex<Vec<String>>>) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&lines);
    (
        Arc::new(move |line: &str| {
            captured
                .lock()
                .expect("captured log lines")
                .push(line.to_owned());
        }),
        lines,
    )
}

#[test]
fn noop_sink_accepts_lines_without_panicking() {
    log_line(&noop_sink(), "brain-sync test line");
}

#[test]
fn runner_lifecycle_and_pass_lines_reach_the_sink() {
    let (sink, lines) = capturing_sink();
    let remote = MemoryRemote::new();
    let mut space = Space::new();
    space.config.log = Arc::clone(&sink);
    let _lease = hold_open(space.state()).unwrap();
    let mut run_options = options();
    run_options.log = sink;
    let running = space.start_with(space.engine(&remote), run_options);
    space.wait_settled();
    space.write("note.md", "hello\n");
    let request = space.enqueue(RequestKind::Publish, &RequestArgs::default());
    space.wait_done(request);
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);

    let lines = lines.lock().expect("captured log lines").clone();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("brain-sync runner started")),
        "runner start is logged: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("brain-sync pass finished")),
        "pass finish is logged: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("brain-sync runner stopped")),
        "runner stop is logged: {lines:?}"
    );
}

#[test]
fn election_retries_are_logged_when_the_lock_is_held() {
    let (sink, lines) = capturing_sink();
    let dir = tempfile::tempdir().expect("a state directory");
    let _held = try_lock(dir.path(), "test")
        .expect("try the runner lock")
        .expect("the first lock wins");
    let second = try_lock_with_log(dir.path(), "test", &sink).expect("try the runner lock again");
    assert!(second.is_none(), "a held lock stays held");
    let lines = lines.lock().expect("captured log lines").clone();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("brain-sync election")),
        "election contention is logged: {lines:?}"
    );
}

#[test]
fn rotate_if_large_moves_an_oversized_log_aside() {
    let dir = tempfile::tempdir().expect("a state directory");
    let log = dir.path().join("rcd.log");
    std::fs::write(&log, vec![b'x'; 64]).expect("write the log");

    assert!(!rotate_if_large(&log, 128).expect("a small log is left alone"));
    assert!(log.exists());

    assert!(rotate_if_large(&log, 32).expect("an oversized log rotates"));
    assert!(!log.exists(), "the oversized log moved aside");
    assert!(
        dir.path().join("rcd.log.prev").exists(),
        "the previous log is kept next to it"
    );
    assert_eq!(RCD_LOG_MAX_BYTES, 10 * 1024 * 1024);
}

#[test]
fn rotate_if_large_tolerates_a_missing_log() {
    let dir = tempfile::tempdir().expect("a state directory");
    let missing = dir.path().join("rcd.log");
    assert!(!rotate_if_large(&missing, 32).expect("a missing log is not an error"));
}
