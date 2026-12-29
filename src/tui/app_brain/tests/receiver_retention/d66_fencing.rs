use super::super::*;
use super::support::{
    accept_channel_job, actor_for, count_ready_notices, count_registrations,
    mark_all_locked_pids_dead, restarted_receiver_app, setup_receiver_app,
};

use crate::server::receiver::Channel;
use crate::state::{ReceiverJobState, ReceiverSessionBinding};

#[test]
fn d66_b1_b2_atomic_terminalize_guards_and_shutdown_during_launch_cleanup() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let (mut app, clock, db) = setup_receiver_app(&temporary);
        let first = accept_channel_job(&app, &db, channel, "shutdown during cleanup", 100);

        let transport = TransportRecording::default();
        transport.fail_next_spawn("simulated spawn error");
        transport.fail_next_shutdown("simulated initial stuck child");
        app.brain.replace_receiver_transport(transport.transport());

        app.tick_receiver();
        assert_eq!(
            count_registrations(app.context.state_db_path()),
            1,
            "{channel:?}: registration must remain active in LaunchCleanupPending"
        );

        // Orderly shutdown while LaunchCleanupPending (next shutdown succeeds):
        // must atomically release registration AND terminalize the job to AnswerReady.
        app.shutdown_receiver_runtime();
        assert_eq!(
            count_registrations(app.context.state_db_path()),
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
        assert_eq!(
            count_ready_notices(app.context.state_db_path(), first.job_id()),
            1,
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
        let (mut app, clock, db) = setup_receiver_app(&temporary);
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

        // Advance past 120s launch expiry WHILE shutdown is still stuck: must NOT RequeuePreAcceptance.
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
            count_registrations(app.context.state_db_path()),
            1,
            "{channel:?}: failed shutdown must keep registration locked"
        );
    }
}

#[test]
fn d66_b1_b2_bound_conversation_fresh_fallback_settles_live_and_never_wedges() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let (mut app, clock, db) = setup_receiver_app(&temporary);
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
        // registration (NO wedge).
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
            count_registrations(app.context.state_db_path()),
            0,
            "{channel:?}: registration must be released"
        );
        assert_eq!(
            count_ready_notices(app.context.state_db_path(), first.job_id()),
            1,
            "{channel:?}: exactly one ready unavailable-notice must be promoted"
        );
    }
}

#[test]
fn d66_b2_b4_dead_pid_restart_cleanup_settles_fenced_launch() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let (mut app, clock, db) = setup_receiver_app(&temporary);
        let first = accept_channel_job(&app, &db, channel, "dead-pid restart cleanup", 100);

        let transport = TransportRecording::default();
        transport.fail_next_spawn("simulated spawn error");
        transport.fail_next_shutdown("stuck child 1");
        transport.fail_next_shutdown("stuck child 2");
        app.brain.replace_receiver_transport(transport.transport());

        app.tick_receiver();
        app.shutdown_receiver_runtime();
        mark_all_locked_pids_dead(app.context.state_db_path());

        let mut restarted = restarted_receiver_app(&temporary, &clock);
        let restarted_transport = TransportRecording::default();
        restarted
            .brain
            .replace_receiver_transport(restarted_transport.transport());

        clock.advance(std::time::Duration::from_secs(125));
        finish_absent_receiver_cleanup(&mut restarted, first.job_id());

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
            count_registrations(app.context.state_db_path()),
            0,
            "{channel:?}: dead-PID restart cleanup must release registration"
        );
        assert_eq!(
            restarted_transport.launch_specs().len(),
            0,
            "{channel:?}: dead-PID restart must NEVER duplicate-spawn fenced uncertain work"
        );
        assert_eq!(
            count_ready_notices(app.context.state_db_path(), first.job_id()),
            1,
            "{channel:?}: dead-PID restart cleanup must promote exactly 1 ready unavailable-notice"
        );
    }
}

#[test]
fn d66_b2_b4_fence_and_terminalize_reject_recovery_attempt_kind() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let (app, clock, db) = setup_receiver_app(&temporary);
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
        let rec_scope = SessionScope::new(
            AgentKind::Claude,
            app.context.workspace().id(),
            actor_for(channel),
        );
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
