use super::receiver_durable_support::{ReceiverClock, accept_email_job};
use super::*;

use crate::server::receiver::Channel;
use crate::state::{ReceiverConversationIdentity, ReceiverJobState, ReceiverSessionBinding};
use crate::tui::receiver::{
    ReceiverRunIdentity, ReceiverSessionRegistration, cleanup_receiver_launch,
};

fn accept_channel_job(
    app: &App,
    db: &Db,
    channel: Channel,
    prompt: &str,
    received_at_unix_ms: u64,
) -> crate::state::ReceiverAcceptance {
    match channel {
        Channel::Email => accept_email_job(app, db, prompt, received_at_unix_ms),
        Channel::Sms => {
            let actor = sms_actor();
            let mut inbound = receiver_job(app, actor.clone(), Channel::Sms, prompt);
            inbound.job_id = uuid::Uuid::new_v4();
            inbound.received_at_unix_ms = received_at_unix_ms;
            inbound.provider_id = Some(format!("provider-{}", inbound.job_id));
            let identity = ReceiverConversationIdentity::sms(
                app.context.workspace().id(),
                actor.user_id().clone(),
            );
            db.accept_receiver_job(&inbound, &identity)
                .expect("accept SMS receiver job")
        }
    }
}

fn count_active_receiver_registrations(state_db_path: &std::path::Path) -> i64 {
    let conn = rusqlite::Connection::open(state_db_path).expect("open state db");
    conn.query_row(
        "SELECT COUNT(*) FROM receiver_session_registrations",
        [],
        |row| row.get(0),
    )
    .expect("count receiver registrations")
}

#[test]
fn d64_cleanup_receiver_launch_preserves_registration_when_shutdown_fails() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let app = test_app(&temporary, &cli, AgentKind::Claude);
    let db = Db::open(app.context.workspace()).expect("state DB");
    let accepted = accept_email_job(&app, &db, "shutdown failure preserves registration", 100);
    let identity = ReceiverRunIdentity::new("d64-inst-1");
    let scope = SessionScope::new(
        AgentKind::Claude,
        app.context.workspace().id(),
        email_actor(),
    );
    let registration = ReceiverSessionRegistration::register_fresh(
        &app.services,
        accepted.conversation_id(),
        &identity,
        42,
        &scope,
    )
    .expect("register fresh receiver session");

    let transport = TransportRecording::default();
    transport.fail_next_shutdown("simulated stuck receiver child");
    let mut controller = app.controller_for_transport(email_actor(), transport.transport());

    let result = cleanup_receiver_launch(Some(registration), &mut controller);
    assert!(
        result.is_err(),
        "cleanup_receiver_launch must report shutdown failure"
    );
    assert_eq!(
        count_active_receiver_registrations(app.context.state_db_path()),
        1,
        "registration MUST remain intact when controller.shutdown() fails"
    );
}

#[test]
fn d64_ordinary_receiver_spawn_error_with_failed_shutdown_retains_exact_ownership_on_email_and_sms() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_channel_job(&app, &db, channel, "first job spawn+shutdown fail", 100);
        let later = accept_channel_job(&app, &db, channel, "later FIFO job", 200);

        let transport = TransportRecording::default();
        transport.fail_next_spawn("simulated post-spawn transport error");
        transport.fail_next_shutdown("simulated stuck child on spawn rollback");
        app.brain.replace_receiver_transport(transport.transport());

        app.tick_receiver();

        assert_eq!(
            transport.launch_specs().len(),
            1,
            "{channel:?}: first job should attempt spawn once"
        );
        assert!(
            !app.brain.has_retained_cleanups(),
            "{channel:?}: ordinary receiver must NOT dump failed controller into brain Additional string"
        );
        assert_eq!(
            count_active_receiver_registrations(app.context.state_db_path()),
            1,
            "{channel:?}: exact receiver session registration must remain locked until shutdown succeeds"
        );
        let first_job = db
            .receiver_job(first.job_id())
            .expect("load first job")
            .expect("first job exists");
        assert_ne!(
            first_job.state(),
            ReceiverJobState::Retrying,
            "{channel:?}: uncertain post-spawn/failed-shutdown work must NOT be pre-spawn retried"
        );
        let later_job = db
            .receiver_job(later.job_id())
            .expect("load later FIFO job")
            .expect("later FIFO job exists");
        assert_eq!(
            later_job.state(),
            ReceiverJobState::Queued,
            "{channel:?}: later FIFO job must stay queued while failed shutdown is unresolved"
        );

        // Next tick: shutdown succeeds, registration is released, durable cleanup finishes.
        app.tick_receiver();
        app.tick_receiver();
        assert_eq!(
            transport.shutdowns(),
            2,
            "{channel:?}: initial failed shutdown + retry tick shutdown = 2 calls"
        );
        assert_eq!(
            count_active_receiver_registrations(app.context.state_db_path()),
            0,
            "{channel:?}: registration must be released once shutdown is confirmed"
        );
        // D66: verify final disposition is Failed (never Retrying/duplicate spawn),
        // claim expiry does not replay uncertain work, exactly one unavailable-notice
        // exists for replyable channels, and the later FIFO job advances!
        let settled_first = db
            .receiver_job(first.job_id())
            .expect("reload first job")
            .expect("first job");
        assert_eq!(
            settled_first.state(),
            ReceiverJobState::AnswerReady,
            "{channel:?}: uncertain launch after confirmed shutdown must terminalize to AnswerReady on replyable channel, got {:?}",
            settled_first.state()
        );
        let first_notices: i64 = rusqlite::Connection::open(app.context.state_db_path())
            .expect("conn")
            .query_row(
                "SELECT COUNT(*) FROM receiver_deliveries
                 WHERE job_id = ?1 AND response_kind = 'unavailable-notice' AND state = 'ready'",
                [first.job_id().to_string()],
                |row| row.get(0),
            )
            .expect("count deliveries");
        assert_eq!(
            first_notices, 1,
            "{channel:?}: exactly one ready unavailable-notice must be recorded for replyable channel"
        );
        // Advance past claim expiry with a fresh recording transport:
        // first job is NEVER re-spawned, and the later FIFO job advances once!
        app.brain.replace_receiver_transport(transport.transport());
        clock.advance(std::time::Duration::from_secs(60));
        app.tick_receiver();
        assert_eq!(
            transport.launch_specs().len(),
            2,
            "{channel:?}: only the later FIFO job should spawn (total 2), never a duplicate retry of first job"
        );
        let later_after = db
            .receiver_job(later.job_id())
            .expect("reload later FIFO job")
            .expect("later FIFO job");
        assert_ne!(
            later_after.state(),
            ReceiverJobState::Queued,
            "{channel:?}: later FIFO job must advance after first job terminalizes"
        );
    }
}

#[test]
fn d64_recovery_spawn_error_with_failed_shutdown_retains_exact_recovery_run_on_email_and_sms() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_channel_job(&app, &db, channel, "recovery spawn+shutdown fail", 100);
        let later = accept_channel_job(&app, &db, channel, "later FIFO recovery follower", 200);

        let session =
            AgentSession::new(uuid::Uuid::new_v4().to_string()).expect("recovery session");
        let _transcript = ClaudeTranscript::create(app.context.workspace().root(), session.as_str());
        let actor = match channel {
            Channel::Email => email_actor(),
            Channel::Sms => sms_actor(),
        };
        let scope = SessionScope::new(AgentKind::Claude, app.context.workspace().id(), actor);
        SessionStore::register(&db, &session, "prior-recovery-owner", 41, &scope)
            .expect("register prior session");
        rusqlite::Connection::open(app.context.state_db_path())
            .expect("conn")
            .execute(
                "UPDATE brain_sessions SET source = 'startup' WHERE agent_session_id = ?1",
                [session.as_str()],
            )
            .expect("mark source");
        SessionStore::release(&db, "prior-recovery-owner").expect("release prior");
        let binding = ReceiverSessionBinding::new(AgentKind::Claude, session.as_str())
            .expect("binding");
        db.update_receiver_conversation(
            first.conversation_id(),
            "portable transcript",
            Some(&binding),
            clock.unix_ms(),
        )
        .expect("bind conversation");
        rusqlite::Connection::open(app.context.state_db_path())
            .expect("conn")
            .execute(
                "UPDATE receiver_jobs
                 SET state = 'retrying', attempt_kind = 'recovery', recovery_count = 1,
                     retry_at_unix_ms = ?1, retry_from_state = 'processing',
                     recovery_expires_at_unix_ms = ?2,
                     absolute_work_expires_at_unix_ms = ?3,
                     claim_owner = NULL, claim_expires_at_unix_ms = NULL,
                     observation_instance = NULL, observation_session_id = NULL,
                     observation_revision = 0
                 WHERE workspace_id = ?4 AND job_id = ?5",
                rusqlite::params![
                    clock.unix_ms(),
                    clock.unix_ms() + 300_000,
                    clock.unix_ms() + 1_800_000,
                    app.context.workspace().id().to_string(),
                    first.job_id().to_string(),
                ],
            )
            .expect("set due recovery");

        let transport = TransportRecording::default();
        transport.fail_next_spawn("simulated recovery spawn error");
        transport.fail_next_shutdown("simulated recovery stuck child");
        app.brain.replace_receiver_transport(transport.transport());

        app.tick_receiver();

        assert_eq!(
            transport.launch_specs().len(),
            1,
            "{channel:?}: recovery should attempt spawn once"
        );
        assert!(
            app.receiver.spawned_recovery_durable_run().is_some(),
            "{channel:?}: recovery spawn error with failed shutdown MUST return Some(SpawnedRecoveryRun) and retain durable cleanup"
        );
        assert_eq!(
            count_active_receiver_registrations(app.context.state_db_path()),
            1,
            "{channel:?}: recovery session registration must stay locked until shutdown succeeds"
        );
        let later_job = db
            .receiver_job(later.job_id())
            .expect("load later job")
            .expect("later job");
        assert_eq!(
            later_job.state(),
            ReceiverJobState::Queued,
            "{channel:?}: later FIFO job must stay queued while recovery shutdown is unresolved"
        );

        // Tick 2 confirms shutdown, releases exact recovery registration, and clears durable run.
        app.tick_receiver();
        assert_eq!(
            transport.shutdowns(),
            2,
            "{channel:?}: initial failed recovery shutdown + retry tick shutdown = 2 calls"
        );
        assert!(
            app.receiver.spawned_recovery_durable_run().is_none(),
            "{channel:?}: spawned recovery cleanup must finish once shutdown succeeds"
        );
        assert_eq!(
            count_active_receiver_registrations(app.context.state_db_path()),
            0,
            "{channel:?}: recovery registration must be released after confirmed cleanup"
        );
        // D66-B4: verify recovery job terminalized to AnswerReady with exactly 1 ready unavailable-notice,
        // and advancing past claim expiry never duplicate-spawns `first`.
        let settled_recovery = db
            .receiver_job(first.job_id())
            .expect("reload first recovery job")
            .expect("first recovery job");
        assert_eq!(
            settled_recovery.state(),
            ReceiverJobState::AnswerReady,
            "{channel:?}: failed recovery after confirmed cleanup must terminalize to AnswerReady"
        );
        let recovery_notices: i64 = rusqlite::Connection::open(app.context.state_db_path())
            .expect("conn")
            .query_row(
                "SELECT COUNT(*) FROM receiver_deliveries
                 WHERE job_id = ?1 AND response_kind = 'unavailable-notice' AND state = 'ready'",
                [first.job_id().to_string()],
                |row| row.get(0),
            )
            .expect("count recovery deliveries");
        assert_eq!(
            recovery_notices, 1,
            "{channel:?}: recovery cleanup must record exactly 1 ready unavailable-notice"
        );
        // Tick after +60s advances the later FIFO follower once and never duplicate-spawns `first`.
        app.brain.replace_receiver_transport(transport.transport());
        clock.advance(std::time::Duration::from_secs(60));
        app.tick_receiver();
        assert_eq!(
            transport.launch_specs().len(),
            2,
            "{channel:?}: only the later FIFO job should spawn (total 2), never a duplicate recovery spawn"
        );
        assert_ne!(
            db.receiver_job(later.job_id())
                .expect("reload later job")
                .expect("later job")
                .state(),
            ReceiverJobState::Queued,
            "{channel:?}: later FIFO job should advance once recovery cleanup completes"
        );
    }
}

#[test]
fn d66_b1_b2_atomic_terminalize_guards_and_shutdown_during_launch_cleanup() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_channel_job(&app, &db, channel, "shutdown during cleanup", 100);

        let transport = TransportRecording::default();
        transport.fail_next_spawn("simulated spawn error");
        transport.fail_next_shutdown("simulated initial stuck child");
        app.brain.replace_receiver_transport(transport.transport());

        app.tick_receiver();
        assert_eq!(
            count_active_receiver_registrations(app.context.state_db_path()),
            1,
            "{channel:?}: registration must remain active in LaunchCleanupPending"
        );

        // Orderly shutdown while LaunchCleanupPending (next shutdown succeeds):
        // must atomically release registration AND terminalize the job to AnswerReady.
        app.shutdown_receiver_runtime();
        assert_eq!(
            count_active_receiver_registrations(app.context.state_db_path()),
            0,
            "{channel:?}: shutdown_receiver_runtime must atomically release registration"
        );
        let settled = db
            .receiver_job(first.job_id())
            .expect("reload job")
            .expect("job");
        assert_eq!(
            settled.state(),
            ReceiverJobState::AnswerReady,
            "{channel:?}: shutdown_receiver_runtime must atomically terminalize LaunchCleanupPending to AnswerReady"
        );
        let notices: i64 = rusqlite::Connection::open(app.context.state_db_path())
            .expect("conn")
            .query_row(
                "SELECT COUNT(*) FROM receiver_deliveries
                 WHERE job_id = ?1 AND response_kind = 'unavailable-notice' AND state = 'ready'",
                [first.job_id().to_string()],
                |row| row.get(0),
            )
            .expect("count notices");
        assert_eq!(
            notices, 1,
            "{channel:?}: exactly one ready unavailable-notice must exist"
        );
        // Reject empty owner in terminalize_uncertain_receiver_launch (D66-B1 guard).
        assert!(
            db.terminalize_uncertain_receiver_launch(
                first.job_id(),
                settled.token(),
                "",
                None,
                clock.unix_ms(),
            )
            .is_err(),
            "{channel:?}: empty owner must be rejected by terminalize_uncertain_receiver_launch"
        );
    }
}

#[test]
fn d66_b1_b2_fenced_launch_cleanup_blocks_125s_requeue_and_preserves_fence_on_failed_shutdown() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_channel_job(&app, &db, channel, "fenced 125s cleanup", 100);

        let transport = TransportRecording::default();
        transport.fail_next_spawn("simulated spawn error");
        transport.fail_next_shutdown("stuck child 1");
        transport.fail_next_shutdown("stuck child 2");
        transport.fail_next_shutdown("stuck child 3");
        app.brain.replace_receiver_transport(transport.transport());

        app.tick_receiver();
        let fenced = db
            .receiver_job(first.job_id())
            .expect("load fenced")
            .expect("fenced");
        assert_eq!(
            fenced.state(),
            ReceiverJobState::Failed,
            "{channel:?}: LaunchCleanupPending must immediately fence job to Failed in SQLite"
        );
        assert!(
            fenced.recovery_cleanup_instance().is_some(),
            "{channel:?}: LaunchCleanupPending must persist recovery_cleanup_instance fence"
        );

        // Advance past 120s launch expiry WHILE shutdown is still stuck: must NOT RequeuePreAcceptance!
        clock.advance(std::time::Duration::from_secs(125));
        app.tick_receiver();
        assert_eq!(
            transport.launch_specs().len(),
            1,
            "{channel:?}: +125s during stuck cleanup must NEVER duplicate-spawn uncertain work"
        );
        // Orderly shutdown while child STILL fails to stop: fence & registration remain intact.
        app.shutdown_receiver_runtime();
        let after_shutdown = db
            .receiver_job(first.job_id())
            .expect("load after shutdown")
            .expect("after shutdown");
        assert_eq!(
            after_shutdown.state(),
            ReceiverJobState::Failed,
            "{channel:?}: failed shutdown must leave durable Failed cleanup fence intact"
        );
        assert!(
            after_shutdown.recovery_cleanup_instance().is_some(),
            "{channel:?}: failed shutdown must keep recovery_cleanup_instance fenced for restart"
        );
        assert_eq!(
            count_active_receiver_registrations(app.context.state_db_path()),
            1,
            "{channel:?}: failed shutdown must keep registration locked"
        );
    }
}

#[test]
fn d66_b1_b2_bound_conversation_fresh_fallback_settles_live_and_never_wedges() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_channel_job(&app, &db, channel, "bound fresh fallback", 100);

        // Seed a prior binding on this conversation whose transcript is absent
        // so Brain falls back to a fresh ordinary launch while conversation
        // retains the prior binding (the exact D66-B1 permanent wedge case).
        let prior_binding = ReceiverSessionBinding::new(AgentKind::Claude, "prior-missing-sess")
            .expect("prior binding");
        db.update_receiver_conversation(
            first.conversation_id(),
            "prior summary",
            Some(&prior_binding),
            clock.unix_ms(),
        )
        .expect("bind prior conversation");

        let transport = TransportRecording::default();
        transport.fail_next_spawn("simulated spawn error");
        transport.fail_next_shutdown("simulated stuck child");
        app.brain.replace_receiver_transport(transport.transport());

        app.tick_receiver();
        assert_eq!(
            db.receiver_job(first.job_id())
                .expect("load fenced")
                .expect("fenced")
                .state(),
            ReceiverJobState::Failed,
            "{channel:?}: bound fresh-fallback must fence to Failed"
        );

        // Tick 2 consumes defer_once; tick 3 confirms shutdown -> MUST acknowledge
        // cleanup, promote notice, clear recovery_cleanup_instance, and release
        // registration (NO wedge!).
        app.tick_receiver();
        app.tick_receiver();
        let settled = db
            .receiver_job(first.job_id())
            .expect("load settled")
            .expect("settled");
        assert_eq!(
            settled.state(),
            ReceiverJobState::AnswerReady,
            "{channel:?}: bound fresh-fallback must settle to AnswerReady, not wedge in Failed"
        );
        assert_eq!(
            settled.recovery_cleanup_instance(),
            None,
            "{channel:?}: recovery_cleanup_instance must be cleared after confirmed cleanup"
        );
        assert_eq!(
            count_active_receiver_registrations(app.context.state_db_path()),
            0,
            "{channel:?}: registration must be released"
        );
        let ready_notices: i64 = rusqlite::Connection::open(app.context.state_db_path())
            .expect("conn")
            .query_row(
                "SELECT COUNT(*) FROM receiver_deliveries
                 WHERE job_id = ?1 AND response_kind = 'unavailable-notice' AND state = 'ready'",
                [first.job_id().to_string()],
                |row| row.get(0),
            )
            .expect("count ready notices");
        assert_eq!(
            ready_notices, 1,
            "{channel:?}: exactly one ready unavailable-notice must be promoted"
        );
    }
}

#[test]
fn d66_b2_b4_dead_pid_restart_cleanup_and_recovery_attempt_guards() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_channel_job(&app, &db, channel, "dead-pid restart cleanup", 100);

        let transport = TransportRecording::default();
        transport.fail_next_spawn("simulated spawn error");
        transport.fail_next_shutdown("stuck child 1");
        transport.fail_next_shutdown("stuck child 2");
        app.brain.replace_receiver_transport(transport.transport());

        app.tick_receiver();
        app.shutdown_receiver_runtime();

        // Simulate prior process exiting: mark locked_pid as a dead PID and start a fresh App.
        rusqlite::Connection::open(app.context.state_db_path())
            .expect("conn")
            .execute("UPDATE brain_sessions SET locked_pid = 999999 WHERE locked_pid IS NOT NULL", [])
            .expect("mark dead pid");

        let mut restarted = test_app(&temporary, &cli, AgentKind::Claude);
        restarted.receiver.record_intent(true);
        restarted
            .services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let restarted_transport = TransportRecording::default();
        restarted
            .brain
            .replace_receiver_transport(restarted_transport.transport());

        clock.advance(std::time::Duration::from_secs(125));
        restarted.tick_receiver();

        let settled = db
            .receiver_job(first.job_id())
            .expect("load settled")
            .expect("settled");
        assert_eq!(
            settled.state(),
            ReceiverJobState::AnswerReady,
            "{channel:?}: dead-PID restart cleanup must settle fenced job to AnswerReady"
        );
        assert_eq!(
            settled.recovery_cleanup_instance(),
            None,
            "{channel:?}: dead-PID restart cleanup must clear recovery_cleanup_instance"
        );
        assert_eq!(
            count_active_receiver_registrations(app.context.state_db_path()),
            0,
            "{channel:?}: dead-PID restart cleanup must release registration"
        );
        assert_eq!(
            restarted_transport.launch_specs().len(),
            0,
            "{channel:?}: dead-PID restart must NEVER duplicate-spawn fenced uncertain work"
        );
        let ready_notices: i64 = rusqlite::Connection::open(app.context.state_db_path())
            .expect("conn")
            .query_row(
                "SELECT COUNT(*) FROM receiver_deliveries
                 WHERE job_id = ?1 AND response_kind = 'unavailable-notice' AND state = 'ready'",
                [first.job_id().to_string()],
                |row| row.get(0),
            )
            .expect("count ready notices");
        assert_eq!(
            ready_notices, 1,
            "{channel:?}: dead-PID restart cleanup must promote exactly 1 ready unavailable-notice"
        );

        // Verify attempt_kind = 'recovery' is rejected by both ordinary fence and terminalize.
        let rec_job = accept_channel_job(&app, &db, channel, "recovery guard check", 200);
        rusqlite::Connection::open(app.context.state_db_path())
            .expect("conn")
            .execute(
                "UPDATE receiver_jobs
                 SET attempt_kind = 'recovery', state = 'launching', claim_owner = 'owner-rec',
                     claim_expires_at_unix_ms = ?2, launch_expires_at_unix_ms = ?2
                 WHERE job_id = ?1",
                rusqlite::params![rec_job.job_id().to_string(), clock.unix_ms() + 30_000],
            )
            .expect("mark recovery");
        let rec_loaded = db
            .receiver_job(rec_job.job_id())
            .expect("load rec")
            .expect("rec");
        let rec_actor = match channel {
            Channel::Email => email_actor(),
            Channel::Sms => sms_actor(),
        };
        let rec_scope = SessionScope::new(AgentKind::Claude, app.context.workspace().id(), rec_actor);
        let rec_session =
            AgentSession::new(uuid::Uuid::new_v4().to_string()).expect("rec guard session");
        let rec_attribution = db
            .register_receiver_session(
                rec_job.conversation_id(),
                &rec_session,
                "owner-rec",
                42,
                &rec_scope,
            )
            .expect("register recovery guard attribution");
        assert_eq!(
            db.fence_uncertain_ordinary_launch(
                rec_loaded.id(),
                rec_loaded.token(),
                "owner-rec",
                &rec_attribution,
                clock.unix_ms(),
            )
            .expect("fence recovery guard"),
            None,
            "{channel:?}: fence_uncertain_ordinary_launch must reject attempt_kind = 'recovery'"
        );
        assert!(
            !db.terminalize_uncertain_receiver_launch(
                rec_loaded.id(),
                rec_loaded.token(),
                "owner-rec",
                Some(&rec_attribution),
                clock.unix_ms(),
            )
            .expect("terminalize recovery guard"),
            "{channel:?}: terminalize_uncertain_receiver_launch must reject attempt_kind = 'recovery'"
        );
    }
}
