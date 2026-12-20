use super::receiver_durable_delivery::ScriptedDeliveryExecution;
use super::receiver_durable_delivery_no_io::delivery_lifecycle_proof;
use super::receiver_durable_support::{
    ReceiverClock, accept_email_job, accept_email_job_in_thread, accept_sms_job,
    publish_valid_completion,
};
use super::*;
use crate::state::{CANCELED_NOTICE_BODY, ReceiverJobState};
use crate::tui::app_brain::receiver::ReceiverCloseOutcome;

fn delivery_summary(
    app: &App,
    job_id: crate::state::ReceiverJobId,
) -> Vec<(String, String, String, i64, i64, Option<String>)> {
    let conn = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT delivery_id, response_kind, state, attempt_count, provider_io_started, fallback_decision
             FROM receiver_deliveries WHERE job_id = ?1 ORDER BY created_at_unix_ms",
        )
        .unwrap();
    stmt.query_map([job_id.to_string()], |row| {
        Ok((
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
            row.get(5)?,
        ))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn canceled_notice_delivers_independently_and_advances_same_sender_and_unrelated_fifo() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.receiver.record_intent(true);
    let clock = ReceiverClock::at_unix_ms(10_000);
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    let db = Db::open(app.context.workspace()).unwrap();

    let first = accept_email_job_in_thread(&app, &db, "thread-a", "first email prompt", 100);
    let second = accept_email_job_in_thread(&app, &db, "thread-a", "second same-sender", 200);
    let third = accept_sms_job(&app, &db, "third unrelated sms", 300);

    let first_transport = TransportRecording::default();
    app.brain
        .replace_receiver_transport(first_transport.transport());
    app.tick_receiver();
    let handle = app.brain.projected_handles()[0];

    // Close first job: freezes immutable delivery_id + unavailable-notice.
    assert_eq!(app.close_receiver_tab(handle), ReceiverCloseOutcome::Canceled);
    let initial = delivery_summary(&app, first.job_id());
    assert_eq!(initial.len(), 1);
    let delivery_id = initial[0].0.clone();
    assert_eq!(initial[0].1, "unavailable-notice");
    assert_eq!(initial[0].2, "ready");

    // Block provider delivery with retryable failure: agent lane must still
    // advance FIFO to second (same sender) while first's delivery retries.
    app.services
        .replace_receiver_delivery_execution(Box::new(ScriptedDeliveryExecution::retryable()));
    let second_transport = TransportRecording::default();
    app.brain
        .replace_receiver_transport(second_transport.transport());
    clock.advance(std::time::Duration::from_secs(2));
    app.tick_receiver();
    assert_eq!(
        second_transport.launch_specs().len(),
        1,
        "same-sender FIFO job must advance while prior cancel notice delivery is blocked"
    );

    // Close second job too; third unrelated SMS job must advance FIFO next.
    let second_handle = app.brain.projected_handles()[0];
    assert_eq!(
        app.close_receiver_tab(second_handle),
        ReceiverCloseOutcome::Canceled
    );
    let third_transport = TransportRecording::default();
    app.brain
        .replace_receiver_transport(third_transport.transport());
    clock.advance(std::time::Duration::from_secs(2));
    app.tick_receiver();
    assert_eq!(
        third_transport.launch_specs().len(),
        1,
        "unrelated FIFO job must advance independently of blocked delivery"
    );

    // Duplicate close and duplicate provider_id never alter delivery_id or
    // resurrect the canceled first job.
    assert_eq!(
        app.close_receiver_tab(handle),
        ReceiverCloseOutcome::AlreadyClosed
    );
    let after_blocked = delivery_summary(&app, first.job_id());
    assert_eq!(after_blocked.len(), 1);
    assert_eq!(after_blocked[0].0, delivery_id);
    assert_eq!(after_blocked[0].1, "unavailable-notice");

    // Once provider delivery succeeds, first reaches Done with exact single notice.
    app.services
        .replace_receiver_delivery_execution(Box::new(ScriptedDeliveryExecution::acknowledged()));
    clock.advance(std::time::Duration::from_secs(60));
    for _ in 0..4 {
        app.tick_receiver();
        clock.advance(std::time::Duration::from_secs(2));
    }
    assert_eq!(
        db.receiver_job(first.job_id()).unwrap().unwrap().state(),
        ReceiverJobState::Done
    );
    let final_rows = delivery_summary(&app, first.job_id());
    assert_eq!(final_rows.len(), 1);
    assert_eq!(final_rows[0].0, delivery_id);
    assert_eq!(final_rows[0].1, "unavailable-notice");
    assert_eq!(final_rows[0].2, "acknowledged");
    let _ = (second, third);
}

#[test]
fn canceled_sms_notice_preserves_ambiguous_post_ack_boundary_across_reopen() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.receiver.record_intent(true);
    let clock = ReceiverClock::at_unix_ms(10_000);
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    let db = Db::open(app.context.workspace()).unwrap();
    let accepted = accept_sms_job(&app, &db, "sms post-ack crash", 100);

    let transport = TransportRecording::default();
    app.brain.replace_receiver_transport(transport.transport());
    app.tick_receiver();
    let handle = app.brain.projected_handles()[0];
    assert_eq!(app.close_receiver_tab(handle), ReceiverCloseOutcome::Canceled);

    // Claim delivery, then inject commit failure on acknowledged result.
    app.services
        .replace_receiver_delivery_execution(Box::new(ScriptedDeliveryExecution::acknowledged()));
    let fault = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
    fault
        .execute_batch(
            "CREATE TRIGGER fail_cancel_ack_commit
             BEFORE UPDATE OF state ON receiver_deliveries
             WHEN OLD.state = 'delivering' AND NEW.state != 'delivering'
             BEGIN SELECT RAISE(FAIL, 'injected cancel ack commit failure'); END;",
        )
        .unwrap();
    app.tick_receiver();
    app.tick_receiver();
    assert_eq!(
        delivery_lifecycle_proof(&app, accepted.job_id()),
        ("delivering".to_owned(), 1, 1, None, None)
    );
    fault
        .execute_batch("DROP TRIGGER fail_cancel_ack_commit;")
        .unwrap();
    drop(fault);
    drop(app);

    // Reopen fresh App after lease expiry: Twilio ambiguity must be preserved
    // without fabricating success or forcing a duplicate send.
    clock.advance(std::time::Duration::from_secs(61));
    let mut reopened = test_app(&temporary, &cli, AgentKind::Claude);
    reopened.receiver.record_intent(true);
    reopened
        .services
        .replace_receiver_sync_runtime(Box::new(clock));
    reopened
        .services
        .replace_receiver_delivery_execution(Box::new(ScriptedDeliveryExecution::acknowledged()));
    reopened.tick_receiver();

    assert_eq!(
        delivery_lifecycle_proof(&reopened, accepted.job_id()),
        (
            "ambiguous".to_owned(),
            1,
            0,
            None,
            Some("provider-acceptance-unknown".to_owned()),
        )
    );
    let rows = delivery_summary(&reopened, accepted.job_id());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, "unavailable-notice");
}

#[test]
fn committed_answer_before_close_preserves_final_answer_without_cancel_notice() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.receiver.record_intent(true);
    let clock = ReceiverClock::at_unix_ms(10_000);
    app.services
        .replace_receiver_sync_runtime(Box::new(clock));
    app.services
        .replace_receiver_delivery_execution(Box::new(ScriptedDeliveryExecution::acknowledged()));
    let db = Db::open(app.context.workspace()).unwrap();
    let accepted = accept_email_job(&app, &db, "answer wins before close", 100);

    let transport = TransportRecording::default();
    app.brain.replace_receiver_transport(transport.transport());
    app.tick_receiver();
    let handle = app.brain.projected_handles()[0];

    publish_valid_completion(&app, "committed final answer body");
    app.tick_receiver();

    let outcome = app.close_receiver_tab(handle);
    assert!(
        matches!(
            outcome,
            ReceiverCloseOutcome::AnswerPreserved | ReceiverCloseOutcome::AlreadyClosed
        ),
        "close after committed answer must preserve final answer, got {outcome:?}"
    );
    let rows = delivery_summary(&app, accepted.job_id());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, "final-answer");
}

#[test]
fn cancel_never_leaks_prompt_text_and_allows_clean_new_conversation() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.receiver.record_intent(true);
    let clock = ReceiverClock::at_unix_ms(10_000);
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    let db = Db::open(app.context.workspace()).unwrap();
    let sentinel = "SECRET-PROMPT-SENTINEL-999";
    let first = accept_email_job(&app, &db, sentinel, 100);

    let transport = TransportRecording::default();
    app.brain.replace_receiver_transport(transport.transport());
    app.tick_receiver();
    let handle = app.brain.projected_handles()[0];
    assert_eq!(app.close_receiver_tab(handle), ReceiverCloseOutcome::Canceled);

    // Verify neither receiver_deliveries nor receiver_jobs.last_error leaks the prompt.
    let conn = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
    let envelope: String = conn
        .query_row(
            "SELECT envelope_json FROM receiver_deliveries WHERE job_id = ?1",
            [first.job_id().to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert!(envelope.contains(CANCELED_NOTICE_BODY));
    assert!(!envelope.contains(sentinel));
    let last_error: Option<String> = conn
        .query_row(
            "SELECT last_error FROM receiver_jobs WHERE job_id = ?1",
            [first.job_id().to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!last_error.unwrap_or_default().contains(sentinel));

    // A later /new message from the same sender launches cleanly.
    let next = accept_email_job(&app, &db, "/new fresh follow-up", 200);
    let next_transport = TransportRecording::default();
    app.brain
        .replace_receiver_transport(next_transport.transport());
    clock.advance(std::time::Duration::from_secs(2));
    app.tick_receiver();
    assert_eq!(next_transport.launch_specs().len(), 1);
    let _ = next;
}
