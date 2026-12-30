use super::super::*;
use super::support::{
    accept_channel_job, count_ready_notices, count_registrations, seed_due_recovery_job,
    setup_receiver_app,
};
use crate::ownership::test_support as owned;
use crate::state::ReceiverJobState;
use crate::tui::receiver::DurableReceiverRun;

#[test]
fn owned_ordinary_email_retains_failed_shutdown() {
    retained(Channel::Email, false);
}
#[test]
fn owned_ordinary_sms_retains_failed_shutdown() {
    retained(Channel::Sms, false);
}
#[test]
fn owned_recovery_email_retains_failed_shutdown() {
    retained(Channel::Email, true);
}
#[test]
fn owned_recovery_sms_retains_failed_shutdown() {
    retained(Channel::Sms, true);
}

fn retained(channel: Channel, recovery: bool) {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, clock, db) = setup_receiver_app(&temporary);
    app.brain.use_real_async_workers_for_test();
    let first = accept_channel_job(&app, &db, channel, "uncertain launch", 100);
    let later = accept_channel_job(&app, &db, channel, "later FIFO job", 200);
    let _transcript = recovery.then(|| {
        seed_due_recovery_job(
            &app,
            &db,
            &clock,
            channel,
            first.job_id(),
            first.conversation_id(),
        )
    });
    let transport = TransportRecording::default();
    transport.fail_next_spawn("failed after spawning");
    transport.fail_next_shutdown("first cleanup could not confirm exit");
    app.brain.replace_receiver_transport(transport.transport());
    let mine = owned::ownership(temporary.path(), "family", true, std::process::id());
    app.context = app.context.with_ownership_for_test(mine);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while transport.launch_specs().is_empty() || app.receiver.has_issued_receiver() {
        assert!(std::time::Instant::now() < deadline, "spawn did not run");
        app.tick_receiver();
        std::thread::yield_now();
    }
    assert_eq!(
        transport.shutdowns(),
        1,
        "the caller must preserve the already failed cleanup"
    );
    assert_eq!(count_registrations(app.context.state_db_path()), 1);
    let rows = crate::ownership::schema::Record::open(temporary.path(), owned::BOOT)
        .unwrap()
        .contents()
        .unwrap()
        .owners;
    assert_eq!(rows.len(), 1);
    let expected = match channel {
        Channel::Email => (crate::ownership::model::SessionRole::Email, "Email"),
        Channel::Sms => (crate::ownership::model::SessionRole::Sms, "SMS"),
    };
    assert_eq!(
        (rows[0].launch.role, rows[0].launch.tab_title.as_str()),
        expected
    );
    assert_eq!(rows[0].launch.frontend, AgentKind::Claude);
    assert_eq!(rows[0].launch.native_id.is_some(), recovery);

    assert_ne!(
        db.receiver_job(first.job_id()).unwrap().unwrap().state(),
        ReceiverJobState::Retrying
    );
    assert_eq!(
        db.receiver_job(later.job_id()).unwrap().unwrap().state(),
        ReceiverJobState::Queued
    );
    let run = app.receiver.take_durable_run();
    assert!(matches!(
        (&run, recovery),
        (DurableReceiverRun::RecoverySpawned(_), true)
            | (DurableReceiverRun::LaunchCleanupPending(_), false)
    ));
    app.receiver.store_durable_run(run);
    assert_eq!(
        crate::ownership::schema::Record::open(temporary.path(), owned::BOOT)
            .unwrap()
            .contents()
            .unwrap()
            .owners
            .len(),
        1
    );
    for _ in 0..3 {
        if count_registrations(app.context.state_db_path()) == 0 {
            break;
        }
        app.tick_receiver();
    }
    assert_eq!(transport.shutdowns(), 2);
    assert_eq!(count_registrations(app.context.state_db_path()), 0);
    assert_eq!(
        db.receiver_job(first.job_id()).unwrap().unwrap().state(),
        ReceiverJobState::AnswerReady
    );
    assert_eq!(
        count_ready_notices(app.context.state_db_path(), first.job_id()),
        1
    );
    assert!(
        crate::ownership::schema::Record::open(temporary.path(), owned::BOOT)
            .unwrap()
            .contents()
            .unwrap()
            .owners
            .is_empty()
    );
    assert_eq!(transport.launch_specs().len(), 1);
}
