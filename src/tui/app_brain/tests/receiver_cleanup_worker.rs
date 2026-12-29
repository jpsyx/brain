//! Absent receiver cleanup must never wait for ownership on the event loop.

use std::sync::mpsc;
use std::time::Duration;

use super::receiver_recovery_authority::DueRecoveryFixture;
use super::*;

use crate::state::{ReceiverNonterminalObservationPhase, ReceiverObservation};

fn absent_cleanup(temporary: &tempfile::TempDir) -> (App, Db, crate::state::ReceiverJobId, String) {
    let mut fixture = DueRecoveryFixture::new(temporary);
    fixture
        .app
        .brain
        .replace_receiver_transport(TransportRecording::default().transport());
    fixture.app.tick_receiver();
    let active = fixture.app.receiver.active_durable_run().unwrap();
    let job_id = active.claim.job().id();
    let instance = active.attribution.instance().to_owned();
    assert!(
        fixture
            .db
            .apply_receiver_observation(
                job_id,
                active.claim.claim().owner(),
                &ReceiverObservation {
                    token: active.claim.job().token(),
                    instance: instance.clone(),
                    session_id: active.attribution.registered_session().as_str().to_owned(),
                    phase: ReceiverNonterminalObservationPhase::Accepted,
                    revision: 1,
                    observed_at_unix_ms: fixture.clock.unix_ms(),
                    authorized_at_unix_ms: fixture.clock.unix_ms(),
                }
            )
            .unwrap()
    );
    fixture.clock.advance(Duration::from_secs(31 * 60));
    let effect = fixture
        .db
        .reconcile_next_receiver_job(fixture.clock.unix_ms())
        .unwrap()
        .unwrap();
    assert_eq!(effect.cleanup_instance(), Some(instance.as_str()));
    let state_path = fixture.app.context.state_db_path().to_owned();
    let clock = fixture.clock.clone();
    drop(fixture);
    rusqlite::Connection::open(state_path)
        .unwrap()
        .execute(
            "UPDATE brain_sessions SET locked_pid = 999999 WHERE brain_instance_id = ?1",
            [&instance],
        )
        .unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(temporary, &cli, AgentKind::Claude);
    app.receiver.record_intent(true);
    app.services.replace_receiver_sync_runtime(Box::new(clock));
    app.brain
        .replace_receiver_transport(TransportRecording::default().transport());
    let db = Db::open(app.context.workspace()).unwrap();
    (app, db, job_id, instance)
}

#[test]
fn absent_cleanup_tick_returns_while_an_ownership_writer_is_held() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, db, job_id, instance) = absent_cleanup(&temporary);
    let ownership = attach_ownership(&mut app, &temporary);
    let writer = rusqlite::Connection::open(&ownership.record_file().path).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let (tick_returned, tick_result) = mpsc::sync_channel(1);
    let returned_before_release = std::thread::scope(|scope| {
        let guard = scope.spawn(move || {
            let returned = tick_result.recv_timeout(Duration::from_secs(1)).is_ok();
            writer.execute_batch("ROLLBACK").unwrap();
            returned
        });
        app.tick_receiver();
        let _ = tick_returned.send(());
        guard.join().unwrap()
    });
    assert!(
        returned_before_release,
        "receiver tick waited for the ownership writer"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while db
        .receiver_job(job_id)
        .unwrap()
        .unwrap()
        .recovery_cleanup_instance()
        .is_some()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "cleanup did not progress after the writer released: {instance}"
        );
        app.tick_receiver();
        std::thread::yield_now();
    }
}

#[test]
fn absent_cleanup_keeps_another_tuis_launch_protected_then_progresses() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, db, job_id, instance) = absent_cleanup(&temporary);
    let ownership = attach_ownership(&mut app, &temporary);
    let other = crate::ownership::test_support::ended(&ownership.home().path, "family");
    let mut identity = crate::ownership::test_support::identity(
        "protected-cleanup",
        "held-session",
        crate::ownership::model::SessionRole::Email,
    );
    identity.instance_id = Some(instance.clone());
    let mut lease = other.claim(identity).unwrap();
    lease.mark_spawning().unwrap();
    let artifacts =
        super::receiver_recovery_native_cleanup::seed_receiver_artifacts(&app, &instance);
    app.tick_receiver();
    wait_for_worker(&mut app);
    assert!(
        db.receiver_job(job_id)
            .unwrap()
            .unwrap()
            .recovery_cleanup_instance()
            .is_some()
    );
    assert!(artifacts.iter().all(|path| path.exists()));
    lease.confirm_exit().unwrap();
    finish_absent_receiver_cleanup(&mut app, job_id);
    assert!(artifacts.iter().all(|path| !path.exists()));
}

#[test]
fn shutdown_cancels_blocked_absent_cleanup_without_releasing_the_registration() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, db, job_id, instance) = absent_cleanup(&temporary);
    let ownership = attach_ownership(&mut app, &temporary);
    let artifacts =
        super::receiver_recovery_native_cleanup::seed_receiver_artifacts(&app, &instance);
    let writer = rusqlite::Connection::open(&ownership.record_file().path).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    app.tick_receiver();
    app.shutdown_receiver_runtime();
    writer.execute_batch("ROLLBACK").unwrap();
    wait_for_worker(&mut app);
    assert!(
        db.receiver_job(job_id)
            .unwrap()
            .unwrap()
            .recovery_cleanup_instance()
            .is_some()
    );
    assert!(artifacts.iter().all(|path| path.exists()));
    finish_absent_receiver_cleanup(&mut app, job_id);
    assert!(artifacts.iter().all(|path| !path.exists()));
}

#[test]
fn shutdown_cancels_absent_cleanup_while_refused_receiver_still_needs_shutdown() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, db, job_id, instance) = absent_cleanup(&temporary);
    let ownership = attach_ownership(&mut app, &temporary);
    let artifacts =
        super::receiver_recovery_native_cleanup::seed_receiver_artifacts(&app, &instance);
    let writer = rusqlite::Connection::open(&ownership.record_file().path).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    app.tick_receiver();
    let recording = TransportRecording::default();
    recording.fail_next_shutdown("still running");
    let controller = AgentController::configured(
        app.context.command(),
        AgentKind::Claude,
        crate::actor::test_actor("receiver"),
        recording.transport(),
    );
    let tab = BrainTab::Session(
        app.brain
            .add_receiver_run(
                uuid::Uuid::new_v4().into(),
                "Refused receiver".to_owned(),
                "refused-receiver-instance".to_owned(),
                controller,
            )
            .unwrap(),
    );
    let admission = app.brain.admissions().find_by_tab(tab).unwrap().clone();
    app.brain.begin_refused_stop(admission);
    app.shutdown_receiver_runtime();
    writer.execute_batch("ROLLBACK").unwrap();
    wait_for_worker(&mut app);
    assert!(app.brain.is_refused_stopping(tab));
    assert!(
        db.receiver_job(job_id)
            .unwrap()
            .unwrap()
            .recovery_cleanup_instance()
            .is_some(),
        "uncancelled cleanup released the registration during quit"
    );
    assert!(artifacts.iter().all(|path| path.exists()));
    assert!(app.shutdown_agent_controllers().is_empty());
    assert_eq!(recording.shutdowns(), 2);
}

fn wait_for_worker(app: &mut App) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while app.services.poll_receiver_absent_cleanup() {
        assert!(
            std::time::Instant::now() < deadline,
            "cleanup worker did not settle"
        );
        std::thread::yield_now();
    }
}
