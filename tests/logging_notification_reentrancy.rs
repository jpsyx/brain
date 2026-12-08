//! Regression test: a session-change callback that itself logs across a
//! rotation must not deadlock.
//!
//! This test initializes the process-global `LOGGER` (`OnceLock`) with a
//! 512-byte rotation threshold. It must run in its own integration test
//! binary so no `--lib` unit test (or `tests/logging_core.rs`) shares that
//! global state.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::mpsc;
use std::time::Duration;

use brain::logging::{
    LogInitConfig, ProcessRole, init_with, log, session_files, set_on_session_change,
};

#[test]
fn session_change_callback_may_log_across_rotation_without_deadlocking() {
    let (done_tx, done_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let directory = tempfile::tempdir().unwrap();
        let _guard = init_with(LogInitConfig {
            role: ProcessRole::Tui,
            workspace: Some("brain".to_owned()),
            verbose: false,
            stdout: false,
            logs_dir: Some(directory.path().join("logs")),
            max_file_bytes: Some(512),
        })
        .unwrap();
        let logged = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&logged);
        set_on_session_change(Some(Arc::new(move |_files| {
            if !seen.swap(true, AtomicOrdering::Relaxed) {
                // Logging from inside the callback rotates the tiny file,
                // which queues another session-change notification.
                log(format!("callback payload {}", "x".repeat(600)));
            }
        })));
        log(format!("trigger payload {}", "y".repeat(600)));
        let file_count = session_files().len();
        set_on_session_change(None);
        let _ = done_tx.send((logged.load(AtomicOrdering::Relaxed), file_count));
    });
    let (logged, file_count) = done_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("session-change callback deadlocked on re-entrant log");
    assert!(logged, "callback never ran");
    assert!(
        file_count >= 2,
        "expected a rotation, got {file_count} files"
    );
}
