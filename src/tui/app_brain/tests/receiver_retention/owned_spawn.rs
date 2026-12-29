use super::super::*;
use super::support::{
    accept_channel_job, count_ready_notices, count_registrations, seed_due_recovery_job,
    setup_receiver_app,
};
use crate::agent::{CancelToken, PendingLaunch, SessionPlan};
use crate::ownership::{handle::Ownership, model::SessionRole, test_support as owned};
use crate::state::ReceiverJobState;
use crate::tui::receiver::{DurableReceiverRun, PreparedReceiverController};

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
    install_ownership_before_spawn(&mut app, &mine, channel);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while transport.launch_specs().is_empty() {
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

// Install the optional Task 6 controller capability only in this fixture.
// Production TUI ownership remains inactive until Task 7.
fn install_ownership_before_spawn(app: &mut App, mine: &Ownership, channel: Channel) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "preparation did not run"
        );
        app.tick_receiver();
        let mut run = app.receiver.take_durable_run();
        let pair = match &mut run {
            DurableReceiverRun::Preparing(prep) => {
                Some((&mut prep.pending, &prep.attribution, false))
            }
            DurableReceiverRun::RecoveryPreparing(prep) => {
                Some((&mut prep.pending, &prep.attribution, true))
            }
            _ => None,
        };
        if let Some((pending, attribution, recovery)) = pair {
            let old = loop {
                if let Some(outcome) = pending.try_poll() {
                    break outcome.unwrap();
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            };
            let plan = if recovery {
                SessionPlan::Resume(attribution.registered_session().clone())
            } else {
                SessionPlan::Fresh(AgentSession::new(uuid::Uuid::new_v4().to_string()).unwrap())
            };
            let role = if channel == Channel::Email {
                SessionRole::Email
            } else {
                SessionRole::Sms
            };
            let request = LaunchRequest::from_trusted_context(
                Arc::clone(&app.context.command().workspace),
                old.controller.actor().clone(),
                plan,
                None,
                app.context.access_mode(),
            )
            .with_hook_metadata(old.prepared.spec.hooks.clone())
            .with_session_role(role, "Receiver");
            drop(old.prepared);
            let controller = old.controller.with_ownership(Some(mine.clone()));
            let prepared = controller.prepare_launch(&request).unwrap();
            *pending = PendingLaunch::spawn(pending.generation(), CancelToken::new(), move |_| {
                Ok(PreparedReceiverController {
                    controller,
                    prepared,
                })
            });
            app.receiver.store_durable_run(run);
            return;
        }
        app.receiver.store_durable_run(run);
        std::thread::yield_now();
    }
}
