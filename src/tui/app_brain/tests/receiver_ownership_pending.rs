use std::time::{Duration, Instant};

use super::receiver_durable_support::{ReceiverClock, accept_email_job, accept_sms_job};
use super::receiver_ownership_cleanup::while_record_busy;
use super::receiver_recovery_authority::DueRecoveryFixture;
use super::receiver_recovery_spawn_authority::advance_clock_after;
use super::*;
use crate::state::ReceiverJobState;
use crate::tui::receiver::{DurableReceiverRun, ReceiverCleanupBoundary, ReceiverLaunchBoundary};

mod unstarted;

#[test]
fn failed_ordinary_launch_cleanup_retries_without_blocking_or_replaying() {
    for kind in AgentKind::ALL {
        for channel in [Channel::Email, Channel::Sms] {
            for maintenance in [false, true] {
                let temporary = tempfile::tempdir().unwrap();
                let (mut app, mine) = test_app_with_ownership(&temporary, kind);
                app.receiver.record_intent(true);
                app.services
                    .replace_receiver_sync_runtime(Box::new(ReceiverClock::new()));
                let db = Db::open(app.context.workspace()).unwrap();
                let job = match channel {
                    Channel::Email => accept_email_job(&app, &db, "failed launch", 100),
                    Channel::Sms => accept_sms_job(&app, &db, "failed launch", 100),
                };
                let transport = TransportRecording::default();
                transport.fail_next_spawn("uncertain synthetic launch");
                transport.fail_next_shutdown("synthetic exit uncertainty");
                app.brain.replace_receiver_transport(transport.transport());
                app.tick_receiver();
                assert_eq!(transport.shutdowns(), 1);
                assert_eq!(owned_launches(&temporary).len(), 1);
                let pending = while_record_busy(&mut app, &mine, maintenance, |app| {
                    app.tick_receiver();
                    app.tick_receiver();
                    let run = app.receiver.take_durable_run();
                    let pending = matches!(run, DurableReceiverRun::LaunchCleanupPending(_));
                    app.receiver.store_durable_run(run);
                    pending
                });
                assert!(pending);
                assert_eq!(transport.shutdowns(), 1);
                assert_ne!(
                    db.receiver_job(job.job_id()).unwrap().unwrap().state(),
                    ReceiverJobState::Retrying
                );
                let deadline = Instant::now() + Duration::from_secs(10);
                while !owned_launches(&temporary).is_empty() {
                    app.tick_receiver();
                    assert!(Instant::now() < deadline);
                }
                assert_eq!(transport.launch_specs().len(), 1);
                assert_eq!(transport.shutdowns(), 2);
                assert_eq!(
                    db.receiver_job(job.job_id()).unwrap().unwrap().state(),
                    ReceiverJobState::AnswerReady
                );
                app.shutdown_receiver_runtime();
                assert!(mine.leave().unwrap().is_empty());
            }
        }
    }
}

#[test]
fn recovery_cleanup_retains_each_existing_stage_without_blocking_or_replaying() {
    for boundary in [
        ReceiverLaunchBoundary::Spawn,
        ReceiverLaunchBoundary::Allocation,
    ] {
        for maintenance in [false, true] {
            let temporary = tempfile::tempdir().unwrap();
            let mut fixture = DueRecoveryFixture::new(&temporary);
            let mine = attach_ownership(&mut fixture.app, &temporary);
            let transport = TransportRecording::default();
            fixture
                .app
                .brain
                .replace_receiver_transport(transport.transport());
            advance_clock_after(&mut fixture.app, boundary, fixture.clock.clone());
            fixture
                .app
                .receiver
                .inject_cleanup_failure(ReceiverCleanupBoundary::Shutdown);
            fixture.app.tick_receiver();
            assert_eq!(transport.launch_specs().len(), 1);
            assert_eq!(transport.shutdowns(), 0);
            let pending = while_record_busy(&mut fixture.app, &mine, maintenance, |app| {
                app.tick_receiver();
                app.tick_receiver();
                let run = app.receiver.take_durable_run();
                let pending = matches!(run, DurableReceiverRun::RecoverySpawned(_));
                app.receiver.store_durable_run(run);
                pending
            });
            assert!(pending);
            assert_eq!(transport.shutdowns(), 0);
            fixture.clock.advance(Duration::from_secs(3 * 60));
            let deadline = Instant::now() + Duration::from_secs(10);
            while !owned_launches(&temporary).is_empty() {
                fixture.app.tick_receiver();
                assert!(Instant::now() < deadline);
            }
            assert_eq!(transport.shutdowns(), 1);
            assert_eq!(transport.launch_specs().len(), 1);
            assert!(owned_launches(&temporary).is_empty());
            assert_eq!(
                fixture
                    .db
                    .receiver_job(fixture.accepted.job_id())
                    .unwrap()
                    .unwrap()
                    .state(),
                ReceiverJobState::AnswerReady
            );
            fixture.app.shutdown_receiver_runtime();
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}

#[test]
fn exited_receiver_cleanup_keeps_navigation_responsive() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        app.receiver.record_intent(true);
        let db = Db::open(app.context.workspace()).unwrap();
        let job = accept_email_job(&app, &db, "exited launch", 100);
        let transport = TransportRecording::default();
        app.brain.replace_receiver_transport(transport.transport());
        app.tick_receiver();
        transport.set_alive(false);
        let pending = while_record_busy(&mut app, &mine, false, |app| {
            app.tick_receiver();
            app.receiver.active_durable_run().is_some()
        });
        assert!(pending);
        assert_eq!(transport.shutdowns(), 0);
        app.tick_receiver();
        assert_eq!(transport.shutdowns(), 1);
        assert!(owned_launches(&temporary).is_empty());
        assert_eq!(
            db.receiver_job(job.job_id()).unwrap().unwrap().state(),
            ReceiverJobState::Launched
        );
        app.shutdown_receiver_runtime();
        assert!(mine.leave().unwrap().is_empty());
    }
}

#[test]
fn pre_spawn_recovery_cleanup_does_not_wait_for_unrelated_abandonment() {
    let temporary = tempfile::tempdir().unwrap();
    let mut fixture = DueRecoveryFixture::new(&temporary);
    let mine = attach_ownership(&mut fixture.app, &temporary);
    let transport = TransportRecording::default();
    fixture
        .app
        .brain
        .replace_receiver_transport(transport.transport());
    advance_clock_after(
        &mut fixture.app,
        ReceiverLaunchBoundary::Registration,
        fixture.clock.clone(),
    );
    fixture
        .app
        .receiver
        .inject_cleanup_failure(ReceiverCleanupBoundary::Shutdown);
    fixture.app.tick_receiver();
    assert_eq!(transport.shutdowns(), 0);
    let unstarted = mine
        .claim(crate::ownership::test_support::identity(
            "abandoned-preparation",
            "abandoned-native",
            crate::ownership::model::SessionRole::Additional,
        ))
        .unwrap();
    drop(unstarted);
    let abandoned = while_record_busy(&mut fixture.app, &mine, false, |app| {
        app.tick_receiver();
        app.tick_receiver();
        mine.has_abandoned()
    });
    assert!(
        abandoned,
        "unrelated preparation remains under maintenance custody"
    );
    assert_eq!(transport.shutdowns(), 1);
    assert!(transport.launch_specs().is_empty());
    mine.retry_abandoned().unwrap();
    assert!(owned_launches(&temporary).is_empty());
    fixture.app.shutdown_receiver_runtime();
    assert!(mine.leave().unwrap().is_empty());
}
