use super::*;
use super::receiver_durable_support::{ReceiverClock, accept_email_job};
use crate::state::{CANCELED_NOTICE_BODY, ReceiverJobState};

pub(super) fn delivery_rows(
    app: &App,
    job_id: crate::state::ReceiverJobId,
) -> Vec<(String, String, String)> {
    let conn = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT response_kind, state, envelope_json
             FROM receiver_deliveries WHERE job_id = ?1 ORDER BY created_at_unix_ms",
        )
        .unwrap();
    stmt.query_map([job_id.to_string()], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn close_active_receiver_cancels_only_that_job_cleans_up_and_advances_fifo() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.receiver.record_intent(true);
    let clock = ReceiverClock::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    let db = Db::open(app.context.workspace()).unwrap();
    let first = accept_email_job(&app, &db, "cancel active email", 100);
    let second = accept_email_job(&app, &db, "second queued email", 200);

    let first_transport = TransportRecording::default();
    app.brain
        .replace_receiver_transport(first_transport.transport());
    app.tick_receiver();
    assert_eq!(first_transport.launch_specs().len(), 1);
    let handle = app.brain.projected_handles()[0];

    // Explicitly close the active receiver tab.
    let outcome = app.close_receiver_tab(handle);
    assert_eq!(
        outcome,
        crate::tui::app_brain::receiver::ReceiverCloseOutcome::Canceled
    );

    assert_eq!(first_transport.launch_specs().len(), 1);
    assert_eq!(first_transport.shutdowns(), 1);
    let first_job = db.receiver_job(first.job_id()).unwrap().unwrap();
    assert_eq!(first_job.state(), ReceiverJobState::AnswerReady);
    assert!(first_job.recovery_cleanup_instance().is_none());
    assert!(first_job.recovery_cleanup_session_id().is_none());

    // Exact single cancel notice in receiver_deliveries.
    let rows = delivery_rows(&app, first.job_id());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "unavailable-notice");
    assert_eq!(rows[0].1, "ready");
    assert!(rows[0].2.contains(CANCELED_NOTICE_BODY));

    // Tick receiver with a new transport: second queued job advances FIFO
    // while first job is never replayed.
    let second_transport = TransportRecording::default();
    app.brain
        .replace_receiver_transport(second_transport.transport());
    clock.advance(std::time::Duration::from_secs(2));
    app.tick_receiver();
    assert_eq!(
        second_transport.launch_specs().len(),
        1,
        "canceling the first receiver job must allow the next queued job to advance"
    );
    assert_eq!(first_transport.launch_specs().len(), 1);
    let _ = second;
}

#[test]
fn close_probing_receiver_cancels_before_spawn_and_marks_notice_ready() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain.use_real_async_workers_for_test();
    app.receiver.record_intent(true);
    let clock = ReceiverClock::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock));
    let db = Db::open(app.context.workspace()).unwrap();
    let accepted = accept_email_job(&app, &db, "cancel while probing", 100);
    let recording = TransportRecording::default();
    app.brain.replace_receiver_transport(recording.transport());

    app.tick_receiver();
    assert!(app.brain.any_panel_visible());
    let handle = app.brain.projected_handles()[0];

    let outcome = app.close_receiver_tab(handle);
    assert_eq!(
        outcome,
        crate::tui::app_brain::receiver::ReceiverCloseOutcome::Canceled
    );
    assert!(!app.brain.any_panel_visible());
    assert!(recording.launch_specs().is_empty());
    let job = db.receiver_job(accepted.job_id()).unwrap().unwrap();
    assert_eq!(job.state(), ReceiverJobState::AnswerReady);

    // Stale close on the already-closed handle is a clean no-op.
    assert_eq!(
        app.close_receiver_tab(handle),
        crate::tui::app_brain::receiver::ReceiverCloseOutcome::AlreadyClosed
    );
}

#[test]
fn repeated_close_during_cleanup_pending_retains_authority_until_shutdown_succeeds() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.receiver.record_intent(true);
    let clock = ReceiverClock::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock));
    let db = Db::open(app.context.workspace()).unwrap();
    let accepted = super::receiver_durable_support::accept_sms_job(
        &app,
        &db,
        "cancel sms with failing shutdown",
        100,
    );

    let transport = TransportRecording::default();
    transport.fail_next_shutdown("simulated pty teardown busy");
    app.brain.replace_receiver_transport(transport.transport());
    app.tick_receiver();
    assert_eq!(transport.launch_specs().len(), 1);
    let handle = app.brain.projected_handles()[0];

    // First Close fails initial teardown: job is frozen in CleanupPending,
    // delivery stays cleanup_gated, and tab remains visible.
    let outcome = app.close_receiver_tab(handle);
    assert_eq!(
        outcome,
        crate::tui::app_brain::receiver::ReceiverCloseOutcome::CleanupRetrying
    );
    let rows = delivery_rows(&app, accepted.job_id());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, "cleanup-gated");

    // Repeated Close while CleanupPending retries cleanup, succeeds now,
    // acknowledges cleanup, and promotes the single notice to ready.
    let second_outcome = app.close_receiver_tab(handle);
    assert_eq!(
        second_outcome,
        crate::tui::app_brain::receiver::ReceiverCloseOutcome::Canceled
    );

    let rows = delivery_rows(&app, accepted.job_id());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "unavailable-notice");
    assert_eq!(rows[0].1, "ready");
    assert!(rows[0].2.contains(CANCELED_NOTICE_BODY));
    let job = db.receiver_job(accepted.job_id()).unwrap().unwrap();
    assert!(job.recovery_cleanup_instance().is_none());
    assert!(job.recovery_cleanup_session_id().is_none());
}

/// The final Close completes cleanup and removes the last receiver tab while
/// focus sits on the brain panel. The panel is empty afterwards, so focus must
/// leave it, or the next key is swallowed.
#[test]
fn final_close_after_cleanup_moves_focus_off_the_emptied_brain_panel() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.receiver.record_intent(true);
    let clock = ReceiverClock::new();
    app.services.replace_receiver_sync_runtime(Box::new(clock));
    let db = Db::open(app.context.workspace()).unwrap();
    super::receiver_durable_support::accept_sms_job(&app, &db, "close the last receiver tab", 100);

    let transport = TransportRecording::default();
    transport.fail_next_shutdown("simulated pty teardown busy");
    app.brain.replace_receiver_transport(transport.transport());
    app.tick_receiver();
    let handle = app.brain.projected_handles()[0];
    app.shell.focus_brain();

    assert_eq!(
        app.close_receiver_tab(handle),
        crate::tui::app_brain::receiver::ReceiverCloseOutcome::CleanupRetrying
    );
    assert_eq!(
        app.close_receiver_tab(handle),
        crate::tui::app_brain::receiver::ReceiverCloseOutcome::Canceled
    );
    assert!(app.brain.projected_handles().is_empty());
    assert_eq!(app.shell.focus(), Panel::Tasks);
}
