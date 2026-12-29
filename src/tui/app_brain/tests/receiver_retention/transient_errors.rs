use super::super::receiver_durable_support::accept_email_job;
use super::super::*;
use super::support::{count_ready_notices, count_registrations, setup_receiver_app};

use crate::state::ReceiverJobState;
use crate::tui::receiver::ReceiverLaunchBoundary;

#[test]
fn d71_b4_prefence_transient_db_error_skips_125s_requeue_and_retries_on_recovery() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, clock, db) = setup_receiver_app(&temporary);
    let first = accept_email_job(&app, &db, "prefence transient error", 100);
    let state_db = app.context.state_db_path().to_path_buf();

    let transport = TransportRecording::default();
    transport.fail_next_spawn("spawn err");
    transport.fail_next_shutdown("stuck 1");
    transport.fail_next_shutdown("stuck 2");
    app.brain.replace_receiver_transport(transport.transport());

    let trigger_db = state_db.clone();
    app.receiver.install_launch_boundary_hook(
        ReceiverLaunchBoundary::Spawn,
        Box::new(move || {
            rusqlite::Connection::open(&trigger_db)
                .expect("db")
                .execute_batch(
                    "CREATE TRIGGER fail_prefence_update
                     BEFORE UPDATE OF recovery_cleanup_instance ON receiver_jobs
                     BEGIN SELECT RAISE(ABORT, 'transient fence error'); END;",
                )
                .expect("install trigger");
        }),
    );

    app.tick_receiver();
    assert_eq!(transport.launch_specs().len(), 1);
    assert_eq!(
        db.receiver_job(first.job_id())
            .unwrap()
            .unwrap()
            .recovery_cleanup_instance(),
        None,
        "initial fence failed due to transient trigger"
    );

    // Advance +125s while trigger is STILL active: prefence_failed = true must skip
    // reconcile_receiver_job() so 120s RequeuePreAcceptance NEVER fires.
    clock.advance(std::time::Duration::from_secs(125));
    app.tick_receiver();
    assert_eq!(
        transport.launch_specs().len(),
        1,
        "prefence_failed must skip reconcile_receiver_job at +125s (0 duplicate spawns)"
    );
    assert_ne!(
        db.receiver_job(first.job_id()).unwrap().unwrap().state(),
        ReceiverJobState::Retrying,
        "must NOT RequeuePreAcceptance while prefence_failed"
    );

    // Clear transient DB error -> next ticks prefence BEFORE reconcile_receiver_job,
    // stop child, acknowledge cleanup, and settle cleanly to AnswerReady.
    rusqlite::Connection::open(&state_db)
        .expect("db")
        .execute_batch("DROP TRIGGER fail_prefence_update;")
        .expect("drop trigger");
    app.tick_receiver();
    app.tick_receiver();
    app.tick_receiver();

    let settled = db.receiver_job(first.job_id()).unwrap().unwrap();
    assert_eq!(settled.state(), ReceiverJobState::AnswerReady);
    assert_eq!(settled.recovery_cleanup_instance(), None);
    assert_eq!(count_registrations(&state_db), 0);
    assert_eq!(count_ready_notices(&state_db, first.job_id()), 1);
    assert_eq!(transport.launch_specs().len(), 1);
}

#[test]
fn d71_b4_recovery_reconciliation_does_not_swallow_other_instance_cleanup_effect() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, _clock, db) = setup_receiver_app(&temporary);
    let first = accept_email_job(&app, &db, "other instance cleanup guard", 100);
    let state_db = app.context.state_db_path().to_path_buf();
    let scope = SessionScope::new(
        AgentKind::Claude,
        app.context.workspace().id(),
        email_actor(),
    );

    let transport = TransportRecording::default();
    transport.fail_next_spawn("spawn err");
    transport.fail_next_shutdown("stuck 1");
    transport.fail_next_shutdown("stuck 2");
    app.brain.replace_receiver_transport(transport.transport());

    app.tick_receiver();
    // Overwrite the durable cleanup fence on the SAME job_id + token so it belongs to
    // a DIFFERENT dead instance `'other-dead-inst'`.
    let other_sess = AgentSession::new("other-dead-sess").expect("sess");
    db.register_receiver_session(
        first.conversation_id(),
        &other_sess,
        "other-dead-inst",
        999_999,
        &scope,
    )
    .expect("register other dead inst");
    rusqlite::Connection::open(&state_db)
        .expect("db")
        .execute(
            "UPDATE receiver_jobs
             SET recovery_cleanup_instance = 'other-dead-inst',
                 recovery_cleanup_session_id = 'other-dead-sess'
             WHERE job_id = ?1",
            [first.job_id().to_string()],
        )
        .expect("reassign fence to other dead inst");

    // recovery.rs must NOT swallow another instance's cleanup effect for the same job/token.
    finish_absent_receiver_cleanup(&mut app, first.job_id());
    let after = db.receiver_job(first.job_id()).unwrap().unwrap();
    assert_eq!(
        after.recovery_cleanup_instance(),
        None,
        "recovery.rs:143 must NOT swallow another instance's cleanup effect for the same job/token"
    );
    assert_eq!(after.state(), ReceiverJobState::AnswerReady);
}

#[test]
fn d71_b4_shutdown_receiver_runtime_preserves_fence_on_artifact_fs_error() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, _clock, db) = setup_receiver_app(&temporary);
    let first = accept_email_job(&app, &db, "shutdown fs error", 100);
    let state_db = app.context.state_db_path().to_path_buf();

    let transport = TransportRecording::default();
    transport.fail_next_spawn("spawn err");
    transport.fail_next_shutdown("initial stuck");
    app.brain.replace_receiver_transport(transport.transport());
    app.tick_receiver();

    let inst = db
        .receiver_job(first.job_id())
        .unwrap()
        .unwrap()
        .recovery_cleanup_instance()
        .expect("fenced inst")
        .to_owned();
    let blocker = app
        .context
        .workspace()
        .paths()
        .cache_dir()
        .join(format!("responses/{inst}.json"));
    std::fs::create_dir_all(&blocker).expect("create dir blocker");

    app.shutdown_receiver_runtime();
    let after = db.receiver_job(first.job_id()).unwrap().unwrap();
    assert_eq!(after.state(), ReceiverJobState::Failed);
    assert_eq!(after.recovery_cleanup_instance(), Some(inst.as_str()));
    assert_eq!(count_registrations(&state_db), 1);
}

#[test]
fn d71_b4_shutdown_receiver_runtime_preserves_fence_on_ack_db_error() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, _clock, db) = setup_receiver_app(&temporary);
    let first = accept_email_job(&app, &db, "shutdown ack db error", 100);
    let state_db = app.context.state_db_path().to_path_buf();

    let transport = TransportRecording::default();
    transport.fail_next_spawn("spawn err");
    transport.fail_next_shutdown("initial stuck");
    app.brain.replace_receiver_transport(transport.transport());
    app.tick_receiver();

    rusqlite::Connection::open(&state_db)
        .expect("db")
        .execute_batch(
            "CREATE TRIGGER fail_ack_delete
             BEFORE DELETE ON receiver_session_registrations
             BEGIN SELECT RAISE(ABORT, 'transient ack db err'); END;",
        )
        .expect("install trigger");

    app.shutdown_receiver_runtime();
    let after = db.receiver_job(first.job_id()).unwrap().unwrap();
    assert_eq!(after.state(), ReceiverJobState::Failed);
    assert!(after.recovery_cleanup_instance().is_some());
    assert_eq!(count_registrations(&state_db), 1);
}

#[test]
fn d71_b4_shutdown_receiver_runtime_preserves_registration_on_unfenced_db_error() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, _clock, db) = setup_receiver_app(&temporary);
    let _ = accept_email_job(&app, &db, "shutdown term/release db error", 100);
    let state_db = app.context.state_db_path().to_path_buf();

    let transport = TransportRecording::default();
    transport.fail_next_spawn("spawn err");
    transport.fail_next_shutdown("initial stuck");
    app.brain.replace_receiver_transport(transport.transport());

    let hook_db = state_db.clone();
    app.receiver.install_launch_boundary_hook(
        ReceiverLaunchBoundary::Spawn,
        Box::new(move || {
            rusqlite::Connection::open(&hook_db)
                .expect("db")
                .execute_batch(
                    "CREATE TRIGGER block_fence_only
                     BEFORE UPDATE OF recovery_cleanup_instance ON receiver_jobs
                     BEGIN SELECT RAISE(ABORT, 'fence blocked'); END;",
                )
                .expect("install");
        }),
    );
    app.tick_receiver();
    rusqlite::Connection::open(&state_db)
        .expect("db")
        .execute_batch(
            "CREATE TRIGGER fail_term_del
             BEFORE DELETE ON receiver_session_registrations
             BEGIN SELECT RAISE(ABORT, 'transient term/release db err'); END;",
        )
        .expect("install release trigger");

    app.shutdown_receiver_runtime();
    assert_eq!(count_registrations(&state_db), 1);
}
