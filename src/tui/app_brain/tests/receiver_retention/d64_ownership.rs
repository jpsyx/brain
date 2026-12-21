use super::super::receiver_durable_support::accept_email_job;
use super::super::*;
use super::support::{
    accept_channel_job, count_ready_notices, count_registrations, seed_due_recovery_job,
    setup_receiver_app,
};

use crate::server::receiver::Channel;
use crate::state::ReceiverJobState;
use crate::tui::receiver::{
    ReceiverRunIdentity, ReceiverSessionRegistration, cleanup_receiver_launch,
};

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
        count_registrations(app.context.state_db_path()),
        1,
        "registration MUST remain intact when controller.shutdown() fails"
    );
}

#[test]
fn d64_ordinary_receiver_spawn_error_with_failed_shutdown_retains_exact_ownership_on_email_and_sms() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let (mut app, clock, db) = setup_receiver_app(&temporary);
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
            count_registrations(app.context.state_db_path()),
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
            count_registrations(app.context.state_db_path()),
            0,
            "{channel:?}: registration must be released once shutdown is confirmed"
        );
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
        assert_eq!(
            count_ready_notices(app.context.state_db_path(), first.job_id()),
            1,
            "{channel:?}: exactly one ready unavailable-notice must be recorded for replyable channel"
        );
        // Advance past claim expiry with a fresh recording transport:
        // first job is NEVER re-spawned, and the later FIFO job advances once.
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
        let (mut app, clock, db) = setup_receiver_app(&temporary);
        let first = accept_channel_job(&app, &db, channel, "recovery spawn+shutdown fail", 100);
        let later = accept_channel_job(&app, &db, channel, "later FIFO recovery follower", 200);
        let _transcript = seed_due_recovery_job(
            &app,
            &db,
            &clock,
            channel,
            first.job_id(),
            first.conversation_id(),
        );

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
            count_registrations(app.context.state_db_path()),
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
            count_registrations(app.context.state_db_path()),
            0,
            "{channel:?}: recovery registration must be released after confirmed cleanup"
        );
        let settled_recovery = db
            .receiver_job(first.job_id())
            .expect("reload first recovery job")
            .expect("first recovery job");
        assert_eq!(
            settled_recovery.state(),
            ReceiverJobState::AnswerReady,
            "{channel:?}: failed recovery after confirmed cleanup must terminalize to AnswerReady"
        );
        assert_eq!(
            count_ready_notices(app.context.state_db_path(), first.job_id()),
            1,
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
