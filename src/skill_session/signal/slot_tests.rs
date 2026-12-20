use std::fs::OpenOptions;
use std::sync::{Arc, Barrier};

use fs2::FileExt as _;

use super::slot::slot_path;
use super::{
    PublishOutcome, clear, done_dir, done_path, read_signal, record_done, record_done_authorized,
    register_slot,
};

fn test_workspace(
    home: &std::path::Path,
    name: &str,
    id: &str,
) -> crate::workspace::WorkspaceContext {
    crate::workspace::WorkspaceContext::new(
        home,
        crate::workspace::WorkspaceId::parse(id).unwrap(),
        crate::workspace::WorkspaceName::parse(name).unwrap(),
        &home.join(name),
        "tester",
        home,
    )
    .unwrap()
}

#[test]
fn unregistered_duplicate_and_retired_signals_never_create_or_overwrite() {
    let temporary = tempfile::tempdir().unwrap();
    let selected = test_workspace(
        temporary.path(),
        "personal",
        "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
    );

    // Unknown token must not create the directory or any file.
    assert_eq!(
        record_done_authorized(&selected, "unknown-token", Some("cap-1"), &[]).unwrap(),
        PublishOutcome::Ignored
    );
    assert!(!done_dir(&selected).exists());

    // Register a live slot, publish with missing require, replay with empty require.
    register_slot(&selected, "run-a", 1, "cap-1").unwrap();
    let missing_path = temporary.path().join("missing.pdf").display().to_string();
    let required = vec![missing_path];
    assert_eq!(
        record_done_authorized(&selected, "run-a", Some("cap-1"), &required).unwrap(),
        PublishOutcome::Recorded
    );
    assert_eq!(
        record_done_authorized(&selected, "run-a", Some("cap-1"), &[]).unwrap(),
        PublishOutcome::AlreadyRecorded
    );
    assert_eq!(read_signal(&selected, "run-a").unwrap().require, required);

    // Retire via clear; subsequent POST writes nothing.
    clear(&selected, "run-a");
    assert_eq!(
        record_done_authorized(&selected, "run-a", Some("cap-1"), &[]).unwrap(),
        PublishOutcome::Ignored
    );
    assert!(!done_path(&selected, "run-a").unwrap().exists());
}

#[test]
fn wrong_capability_and_malformed_existing_signal_never_write_or_overwrite() {
    let temporary = tempfile::tempdir().unwrap();
    let selected = test_workspace(
        temporary.path(),
        "personal",
        "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
    );
    register_slot(&selected, "run-b", 1, "cap-good").unwrap();

    // Wrong capability is ignored without writing.
    assert_eq!(
        record_done_authorized(&selected, "run-b", Some("cap-wrong"), &[]).unwrap(),
        PublishOutcome::Ignored
    );
    assert!(!done_path(&selected, "run-b").unwrap().exists());

    // Malformed existing signal is NEVER overwritten.
    let done = done_path(&selected, "run-b").unwrap();
    std::fs::write(&done, "{corrupt").unwrap();
    assert_eq!(
        record_done_authorized(&selected, "run-b", Some("cap-good"), &[]).unwrap(),
        PublishOutcome::AlreadyRecorded
    );
    assert_eq!(std::fs::read_to_string(&done).unwrap(), "{corrupt");
}

#[test]
fn concurrent_retirement_blocks_waiter_holding_slot_lock_from_publishing() {
    let temporary = tempfile::tempdir().unwrap();
    let selected = Arc::new(test_workspace(
        temporary.path(),
        "personal",
        "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
    ));
    register_slot(&selected, "run-race", 7, "cap-race").unwrap();
    let slot = slot_path(&selected, "run-race").unwrap();

    // Hold the exclusive slot lock while spawning a retirement thread; release
    // lock so retirement runs and invalidates the slot, then verify publish fails
    // revalidation cleanly.
    let holder = OpenOptions::new().read(true).write(true).open(&slot).unwrap();
    holder.lock_exclusive().unwrap();

    let barrier = Arc::new(Barrier::new(2));
    let ws_bg = Arc::clone(&selected);
    let b_bg = Arc::clone(&barrier);
    let retire_thread = std::thread::spawn(move || {
        b_bg.wait();
        clear(&ws_bg, "run-race");
    });

    barrier.wait();
    std::thread::sleep(std::time::Duration::from_millis(20));
    drop(holder);
    retire_thread.join().unwrap();

    assert_eq!(
        record_done_authorized(&selected, "run-race", Some("cap-race"), &[]).unwrap(),
        PublishOutcome::Ignored
    );
    assert!(!done_path(&selected, "run-race").unwrap().exists());
    record_done(&selected, "run-race", &[]).unwrap();
    assert!(!done_path(&selected, "run-race").unwrap().exists());
}
