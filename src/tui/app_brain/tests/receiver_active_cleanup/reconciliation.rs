use super::*;
use crate::tui::receiver::ReceiverCleanupBoundary;

#[test]
fn late_ordinary_reconciliation_takes_over_failed_owner_loss_cleanup() {
    late_reconciliation(false);
}

#[test]
fn ordinary_observation_cas_loss_retains_the_same_exact_cleanup_authority() {
    late_reconciliation(true);
}

#[test]
fn late_ordinary_reconciliation_takes_over_a_successful_stop_before_detach() {
    each(|mut f| {
        f.app
            .receiver
            .inject_cleanup_failure(ReceiverCleanupBoundary::Artifacts);
        let (native, effect) = race_reconciliation(&mut f, false);
        assert!(!f.lifecycle.exists());
        assert!(
            f.attachment.exists(),
            "lost custody before cleanup acknowledgement"
        );
        assert!(f.artifacts.iter().all(|path| path.exists()));
        f.assert_input_blocked();
        assert!(
            !SessionStore::claim(&f.db, &native, "before-ack", 78, f.attribution.scope()).unwrap()
        );
        assert_eq!(
            f.db.receiver_job(effect.job_id())
                .unwrap()
                .unwrap()
                .recovery_cleanup_instance(),
            Some(f.attribution.instance())
        );
        f.app.tick_receiver();
        f.assert_stopped();
        assert_eq!(f.transport.shutdowns(), 1);
        assert_eq!(
            f.db.receiver_job(effect.job_id()).unwrap().unwrap().state(),
            ReceiverJobState::AnswerReady
        );
        assert!(
            SessionStore::claim(&f.db, &native, "after-ack", 79, f.attribution.scope()).unwrap()
        );
        SessionStore::release(&f.db, "after-ack").unwrap();
    });
}

fn race_reconciliation(
    f: &mut support::Fixture,
    observation_race: bool,
) -> (AgentSession, crate::state::ReceiverReconciliationEffect) {
    let native = rotate_active_session(&f.app, &uuid::Uuid::new_v4().to_string());
    write_active_snapshot(
        &f.app,
        &native,
        1,
        "accepted",
        Some(f.clock.unix_ms()),
        None,
        None,
    );
    f.app.tick_receiver();
    assert_eq!(
        f.db.receiver_job(f.claim.job().id())
            .unwrap()
            .unwrap()
            .state(),
        ReceiverJobState::Accepted
    );
    if observation_race {
        write_active_snapshot(
            &f.app,
            &native,
            2,
            "progressing",
            Some(f.clock.unix_ms()),
            Some(f.clock.unix_ms()),
            None,
        );
    }
    rusqlite::Connection::open(f.app.context.state_db_path())
        .unwrap()
        .execute(
            "UPDATE receiver_jobs SET absolute_work_expires_at_unix_ms = ?1 WHERE job_id = ?2",
            rusqlite::params![f.clock.unix_ms() + 1, f.claim.job().id().to_string()],
        )
        .unwrap();
    let racing_db = Db::open(f.app.context.workspace()).unwrap();
    let racing_clock = f.clock.clone();
    let (sent, received) = std::sync::mpsc::sync_channel(1);
    let race = Box::new(move || {
        racing_clock.advance(Duration::from_millis(1));
        sent.send(
            racing_db
                .reconcile_next_receiver_job(racing_clock.unix_ms())
                .unwrap()
                .unwrap(),
        )
        .unwrap();
    });
    if observation_race {
        f.app
            .receiver
            .install_after_observation_validation_hook(race);
    } else {
        f.app.receiver.install_after_restart_scan_hook(race);
    }
    f.app.tick_receiver();

    let effect = received.try_recv().expect("late exact reconciliation");
    assert_eq!(effect.job_id(), f.claim.job().id());
    assert_eq!(effect.token(), f.claim.job().token());
    assert_eq!(effect.cleanup_instance(), Some(f.attribution.instance()));
    assert_eq!(effect.cleanup_session_id(), Some(native.as_str()));
    assert_eq!(f.transport.shutdowns(), 1);
    (native, effect)
}

fn late_reconciliation(observation_race: bool) {
    each(|mut f| {
        f.transport
            .fail_next_shutdown("late reconciliation requires retained stop");
        let (native, effect) = race_reconciliation(&mut f, observation_race);
        f.assert_retained();
        f.assert_input_blocked();
        assert!(
            !SessionStore::claim(&f.db, &native, "competing", 77, f.attribution.scope()).unwrap()
        );
        assert!(
            !f.db
                .acknowledge_receiver_recovery_cleanup(
                    effect.job_id(),
                    effect.token(),
                    f.attribution.instance(),
                    "wrong-native",
                    f.clock.unix_ms()
                )
                .unwrap()
        );
        assert!(
            !f.db
                .receiver_cleanup_registration_is_stale(&effect)
                .unwrap()
        );

        f.app
            .receiver
            .inject_cleanup_failure(ReceiverCleanupBoundary::Artifacts);
        f.app.tick_receiver();
        assert_eq!(f.transport.shutdowns(), 2);
        assert!(!f.lifecycle.exists());
        assert!(f.attachment.exists());
        assert!(f.artifacts.iter().all(|path| path.exists()));
        let run = f.app.receiver.take_durable_run();
        let DurableReceiverRun::CleanupPending(pending) = &run else {
            panic!("late effect did not adopt Active")
        };
        assert_eq!(pending.effect, effect);
        assert_eq!(pending.active.claim, f.claim);
        assert_eq!(pending.active.attribution, f.attribution);
        assert!(pending.shutdown_complete);
        assert!(!pending.artifacts_removed);
        f.app.receiver.store_durable_run(run);

        f.app
            .receiver
            .inject_cleanup_failure(ReceiverCleanupBoundary::Acknowledgement);
        f.app.tick_receiver();
        assert_eq!(f.transport.shutdowns(), 2);
        assert!(f.artifacts.iter().all(|path| !path.exists()));
        assert!(f.attachment.exists());
        assert!(
            !SessionStore::claim(&f.db, &native, "before-ack", 78, f.attribution.scope()).unwrap()
        );
        assert_eq!(
            f.db.receiver_job(effect.job_id())
                .unwrap()
                .unwrap()
                .recovery_cleanup_instance(),
            Some(f.attribution.instance())
        );

        f.app.tick_receiver();
        f.assert_stopped();
        assert_eq!(
            f.db.receiver_job(effect.job_id()).unwrap().unwrap().state(),
            ReceiverJobState::AnswerReady
        );
        assert!(
            SessionStore::claim(&f.db, &native, "after-ack", 79, f.attribution.scope()).unwrap()
        );
        SessionStore::release(&f.db, "after-ack").unwrap();
    });
}
