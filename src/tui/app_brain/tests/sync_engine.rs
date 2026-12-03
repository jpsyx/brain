//! The TUI on a v2 workspace (plan unit M5.4), with a fake engine in
//! `AppServices`: what startup, shutdown, the footer, "Sync brain now" and
//! the conflict review ask of the runner.

use brain_sync::client::{Phase, RequestKind};

use super::sync_support::{idle_status, tick, v2_app};
use super::*;
use crate::tui::action::GlobalAction;
use crate::tui::modal_state::FlashKind;

#[test]
fn start_takes_a_lease_and_submits_one_discover() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);

    app.start_sync_engine();

    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.holds(), 1);
    assert_eq!(engine.released(), 0);
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert!(
        app.status.triage_gate_is_armed(),
        "the nudge waits for the check or five seconds"
    );
}

#[test]
fn shutdown_starts_no_sync() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();

    app.release_sync_lease();
    app.release_sync_lease();

    assert_eq!(engine.released(), 1);
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
}

#[test]
fn sync_now_submits_a_sync_request() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();

    app.execute_global_action(GlobalAction::SyncBrainNow);

    assert_eq!(engine.kinds(), [RequestKind::Discover, RequestKind::Sync]);
    assert!(matches!(
        app.status.flash(),
        Some(FlashKind::Info(text)) if text == "✓ sync requested"
    ));
}

#[test]
fn the_footer_shows_a_running_pass_and_standing_warnings() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();
    let mut status = idle_status();
    status.phase = Phase::Discovering;
    status.conflicts = 2;
    engine.set_status(status);

    app.status.set_sync_poll_deadline(std::time::Instant::now());
    app.tick_sync_status();

    assert_eq!(
        app.status.sync_status(),
        Some("↻ syncing: checking the remote")
    );
    assert!(
        app.status
            .persistent_warning()
            .is_some_and(|warning| warning.starts_with("⚠ 2 sync conflicts"))
    );
    assert_eq!(
        engine.kinds(),
        [RequestKind::Discover],
        "reading starts nothing"
    );
}

#[test]
fn a_stopped_runner_with_revisions_waiting_is_asked_for_once_and_warned_about() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();
    let mut stopped = idle_status();
    stopped.phase = Phase::Stopped;
    stopped.outbox = 2;
    engine.set_status(stopped);

    tick(&mut app);
    tick(&mut app);

    assert_eq!(engine.kinds(), [RequestKind::Discover, RequestKind::Sync]);
    assert!(
        app.status
            .persistent_warning()
            .is_some_and(|warning| warning.starts_with("⚠ sync stopped with 2 changes waiting")),
        "{:?}",
        app.status.persistent_warning()
    );
}

#[test]
fn a_task_edit_while_no_runner_is_alive_asks_for_one_naming_the_tables() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();
    let mut stopped = idle_status();
    stopped.phase = Phase::Stopped;
    engine.set_status(stopped);
    tick(&mut app);
    assert_eq!(engine.kinds(), [RequestKind::Discover], "nothing waits yet");

    let tasks = app.context.workspace().root().join("tasks/tasks.csv");
    std::fs::File::options()
        .write(true)
        .open(&tasks)
        .and_then(|file| {
            file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
        })
        .unwrap();
    tick(&mut app);

    let submitted = engine.submitted();
    assert_eq!(submitted.len(), 2);
    let (kind, args) = &submitted[1];
    assert_eq!(*kind, RequestKind::Sync);
    let paths: Vec<&str> = args.paths.iter().map(brain_sync::RelPath::as_str).collect();
    assert_eq!(paths, ["tasks/tasks.csv", "tasks/habits.csv"]);
}

#[test]
fn the_task_tables_reload_once_per_rise_of_the_apply_generation() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();
    let tick = |app: &mut App| {
        app.status.set_sync_poll_deadline(std::time::Instant::now());
        app.tick_sync_status();
    };
    engine.set_status(idle_status());
    tick(&mut app);
    let before = app.tasks.snapshot_revision();

    tick(&mut app);
    assert_eq!(
        app.tasks.snapshot_revision(),
        before,
        "no install, no reload"
    );

    let mut applied = idle_status();
    applied.apply_generation = 1;
    engine.set_status(applied);
    tick(&mut app);
    let after = app.tasks.snapshot_revision();
    assert_ne!(after, before, "an install reloads the tables");

    tick(&mut app);
    assert_eq!(app.tasks.snapshot_revision(), after);
}

#[test]
fn the_triage_gate_waits_for_a_fresh_check_then_refreshes() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    let clock = super::receiver_sync::TestReceiverSyncRuntime::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    engine.set_status(idle_status());
    app.start_sync_engine();

    app.tick_triage_gate();
    assert!(app.status.triage_gate_is_armed(), "no check yet");

    let mut checked = idle_status();
    checked.last_check_ms = Some(i64::try_from(clock.unix_ms()).unwrap() + 100);
    engine.set_status(checked);
    clock.advance(std::time::Duration::from_millis(600));
    app.tick_triage_gate();

    assert!(
        !app.status.triage_gate_is_armed(),
        "a fresh check with nothing to apply opens the gate"
    );
    assert!(
        !matches!(app.status.flash(), Some(FlashKind::Error(_))),
        "the post-sync refresh ran cleanly"
    );
}
