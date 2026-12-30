use super::*;
use crate::tui::app_brain::receiver::preparation::PreparationAuthority;
use crate::tui::state::AdmissionKind;

#[test]
fn the_issued_worker_renews_its_own_claim_across_the_original_expiry() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let (mut f, release) = hold_entry(temporary, kind, channel, &recording);
        f.clock.advance(Duration::from_secs(24));
        f.app.tick_receiver();
        f.clock.advance(Duration::from_secs(24));
        release.send(()).unwrap();
        f.unread();
        f.app.tick_receiver();
        assert_eq!(
            f.app
                .receiver
                .active_durable_run()
                .unwrap()
                .claim
                .job()
                .id(),
            f.job.job_id()
        );
        assert_eq!(recording.launch_specs().len(), 1);
        f.app.shutdown_receiver_runtime();
        assert!(f.mine.leave().unwrap().is_empty());
    });
}

#[test]
fn a_possible_child_cannot_be_requeued_after_the_launch_deadline() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let (mut f, release) = hold_entry(temporary, kind, channel, &recording);
        f.clock.advance(Duration::from_secs(125));
        f.app.tick_receiver();
        f.app.tick_receiver();
        let registered = registrations(&f.app);
        release.send(()).unwrap();
        assert_eq!(registered.len(), 1);
        f.drain();
        assert_eq!(recording.launch_specs().len(), 1);
        assert_eq!(delivery_rows(&f.app, f.job.job_id()).len(), 1);
    });
}

#[test]
fn expired_budget_and_lost_server_or_intent_prevent_unread_adoption() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        f.app.receiver.record_intent(false);
        f.app.receiver.record_intent(true);
        f.drain();
        assert_eq!(recording.shutdowns(), 1);
    });
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        f.app.receiver.set_server_registered(false);
        f.app.receiver.set_server_registered(true);
        f.drain();
        assert_eq!(recording.shutdowns(), 1);
    });
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        let mut run = f.app.receiver.take_durable_run();
        let DurableReceiverRun::Issued(issued) = &mut run else {
            panic!("not issued")
        };
        issued.authority = PreparationAuthority::begin(
            f.handle.generation,
            Instant::now()
                .checked_sub(Duration::from_secs(121))
                .unwrap(),
        );
        f.app.receiver.store_durable_run(run);
        f.drain();
        assert_eq!(recording.shutdowns(), 1);
    });
}

#[test]
fn lost_ownership_at_adoption_cannot_attach_the_controller() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        let record = f.mine.record_file().path.clone();
        let retained = record.with_extension("retained");
        std::fs::rename(&record, &retained).unwrap();
        f.app.tick_receiver();
        std::fs::rename(&retained, &record).unwrap();
        assert!(f.app.receiver.active_durable_run().is_none());
        assert!(f.app.brain.receiver_run_observations().is_empty());
        assert_eq!(recording.shutdowns(), 1);
        assert_eq!(recording.launch_specs().len(), 1);
        f.app.tick_receiver();
        assert!(registrations(&f.app).is_empty());
    });
}

#[test]
fn stale_generation_and_wrong_job_cannot_close_or_remove_a_new_admission() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        let later = accept_email_job(&f.app, &f.db, "next", 200);
        let registry = f.app.brain.admissions_mut();
        registry.remove(f.handle).unwrap();
        let BrainTab::Session(id) = f.handle.tab else {
            unreachable!()
        };
        registry.set_next_tab_id_for_test(id.0);
        let replacement = registry
            .admit_session(AdmissionKind::Receiver(later.job_id()), "later")
            .unwrap();
        assert_ne!(f.handle, replacement);
        assert_eq!(
            f.app.close_receiver_tab(f.handle),
            ReceiverCloseOutcome::AlreadyClosed
        );
        assert!(delivery_rows(&f.app, f.job.job_id()).is_empty());
        f.drain();
        assert_eq!(f.app.brain.projected_handles(), [replacement]);
        assert_eq!(
            f.db.receiver_job(later.job_id()).unwrap().unwrap().state(),
            ReceiverJobState::Queued
        );
    });
}

#[test]
fn a_changed_starting_admission_prevents_transport_entry() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.app.brain.admissions_mut().mark_live(f.handle).unwrap();
        f.app.tick_receiver();
        assert!(!f.app.receiver.has_issued_receiver());
        assert_eq!(f.app.brain.projected_handles(), [f.handle]);
        assert!(recording.launch_specs().is_empty());
        assert!(registrations(&f.app).is_empty());
        assert!(f.mine.leave().unwrap().is_empty());
    });
}

#[test]
fn post_spawn_and_post_allocation_loss_retain_the_exact_child_during_contention() {
    for boundary in [
        ReceiverLaunchBoundary::Spawn,
        ReceiverLaunchBoundary::Allocation,
    ] {
        for_each_receiver(|temporary, kind, channel| {
            let recording = TransportRecording::default();
            let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
            f.issue();
            f.unread();
            let clock = f.clock.clone();
            f.app.receiver.install_launch_boundary_hook(
                boundary,
                Box::new(move || clock.advance(Duration::from_secs(31))),
            );
            while_record_busy(&mut f.app, &f.mine, false, App::tick_receiver);
            assert_eq!(recording.shutdowns(), 0);
            f.assert_fenced();
            f.drain();
            assert_eq!(recording.shutdowns(), 1);
            assert_eq!(recording.launch_specs().len(), 1);
        });
    }
}

#[test]
fn a_failed_launch_commit_does_not_leave_a_running_child_or_replay_the_job() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        rusqlite::Connection::open(f.app.context.state_db_path())
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER reject_launch BEFORE UPDATE OF state ON receiver_jobs
             WHEN NEW.state = 'launched' BEGIN SELECT RAISE(ABORT, 'commit refused'); END;",
            )
            .unwrap();
        recording.fail_next_shutdown("unconfirmed");
        f.app.tick_receiver();
        f.assert_fenced();
        f.drain();
        assert_eq!(recording.shutdowns(), 2);
        assert_eq!(recording.launch_specs().len(), 1);
    });
}

#[test]
fn loss_of_the_current_job_cannot_release_a_different_registration() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        let actor =
            f.db.receiver_job(f.job.job_id())
                .unwrap()
                .unwrap()
                .inbound()
                .actor
                .clone();
        let other_scope = SessionScope::new(kind, f.app.context.workspace().id(), actor);
        let other = AgentSession::new(uuid::Uuid::new_v4().to_string()).unwrap();
        f.db.register_receiver_session(
            f.job.conversation_id(),
            &other,
            "replacement",
            42,
            &other_scope,
        )
        .unwrap();
        rusqlite::Connection::open(f.app.context.state_db_path())
            .unwrap()
            .execute(
                "UPDATE receiver_jobs SET claim_owner = 'replacement' WHERE job_id = ?1",
                [f.job.job_id().to_string()],
            )
            .unwrap();
        let close = f.app.close_receiver_tab(f.handle);
        f.app.tick_receiver();
        f.app.tick_receiver();
        assert_eq!(close, ReceiverCloseOutcome::DeferredError);
        assert_eq!(registrations(&f.app), ["replacement"]);
        assert!(delivery_rows(&f.app, f.job.job_id()).is_empty());
        assert_eq!(recording.shutdowns(), 1);
        assert!(f.mine.leave().unwrap().is_empty());
    });
}

#[test]
fn a_different_dead_instances_cleanup_can_finish_while_an_issued_worker_is_held() {
    let temporary = tempfile::tempdir().unwrap();
    let recording = TransportRecording::default();
    let (mut f, release) = hold_entry(&temporary, AgentKind::Claude, Channel::Email, &recording);
    let later = accept_email_job(&f.app, &f.db, "independent stale work", 200);
    let other_scope = SessionScope::new(
        AgentKind::Claude,
        f.app.context.workspace().id(),
        email_actor(),
    );
    let other = AgentSession::new("other-dead-sess").unwrap();
    f.db.register_receiver_session(
        later.conversation_id(),
        &other,
        "other-dead-inst",
        999_999,
        &other_scope,
    )
    .unwrap();
    rusqlite::Connection::open(f.app.context.state_db_path()).unwrap().execute(
        "UPDATE receiver_jobs SET state = 'failed', recovery_cleanup_instance = 'other-dead-inst',
          recovery_cleanup_session_id = 'other-dead-sess', last_error = 'recovery-pre-acceptance-exhausted' WHERE job_id = ?1",
        [later.job_id().to_string()],
    ).unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline && registrations(&f.app).len() == 2 {
        f.app.tick_receiver();
        std::thread::yield_now();
    }
    let remaining = registrations(&f.app);
    release.send(()).unwrap();
    f.unread();
    f.app.tick_receiver();
    assert_eq!(
        remaining,
        [f.app
            .receiver
            .active_durable_run()
            .unwrap()
            .attribution
            .instance()]
    );
    f.app.shutdown_receiver_runtime();
    assert!(f.mine.leave().unwrap().is_empty());
}

#[test]
fn a_finished_failed_spawn_rolls_back_without_retry_when_the_claim_has_expired() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        recording.fail_next_spawn("worker reported failure");
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        f.clock.advance(Duration::from_secs(31));
        f.app.tick_receiver();
        let job = f.db.receiver_job(f.job.job_id()).unwrap().unwrap();
        assert_eq!(job.state(), ReceiverJobState::Launching);
        assert_eq!(job.retry_count(), 0);
        assert!(registrations(&f.app).is_empty());
        assert!(delivery_rows(&f.app, f.job.job_id()).is_empty());
        assert!(f.app.brain.receiver_run_observations().is_empty());
        assert_eq!(recording.launch_specs().len(), 1);
        assert!(f.mine.leave().unwrap().is_empty());
    });
}
