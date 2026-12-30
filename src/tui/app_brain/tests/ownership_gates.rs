use super::receiver_durable_support::accept_email_job;
use super::receiver_recovery_authority::DueRecoveryFixture;
use super::*;
use crate::tui::app_ownership::OwnershipWork;
use crate::tui::receiver::DurableReceiverRun;

pub(super) fn join_preparation(app: &mut App, preparing: bool, recovery: bool) {
    let mut run = app.receiver.take_durable_run();
    let worker = match (&mut run, preparing, recovery) {
        (DurableReceiverRun::Probing(probe), false, false) => probe.pending.take_worker(),
        (DurableReceiverRun::RecoveryProbing(probe), false, true) => probe.pending.take_worker(),
        (DurableReceiverRun::Preparing(prep), true, false) => prep.pending.take_worker(),
        (DurableReceiverRun::RecoveryPreparing(prep), true, true) => prep.pending.take_worker(),
        _ => panic!("unexpected preparation phase"),
    };
    worker.unwrap().join().unwrap();
    app.receiver.store_durable_run(run);
}

pub(super) fn assert_held_phase(app: &mut App, preparing: bool, recovery: bool) {
    let run = app.receiver.take_durable_run();
    assert!(matches!(
        (&run, preparing, recovery),
        (DurableReceiverRun::Probing(_), false, false)
            | (DurableReceiverRun::RecoveryProbing(_), false, true)
            | (DurableReceiverRun::Preparing(_), true, false)
            | (DurableReceiverRun::RecoveryPreparing(_), true, true)
    ));
    app.receiver.store_durable_run(run);
}

#[test]
fn lost_record_holds_ordinary_preparation_without_losing_cleanup_custody() {
    for kind in AgentKind::ALL {
        for preparing in [false, true] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            app.brain.use_real_async_workers_for_test();
            app.receiver.record_intent(true);
            let db = Db::open(app.context.workspace()).unwrap();
            accept_email_job(&app, &db, "queued test message", 100);
            let recording = TransportRecording::default();
            app.brain.replace_receiver_transport(recording.transport());
            app.tick_receiver();
            join_preparation(&mut app, false, false);
            if preparing {
                app.tick_receiver();
                join_preparation(&mut app, true, false);
            }
            let path = &mine.record_file().path;
            let retained = path.with_extension("retained");
            std::fs::rename(path, &retained).unwrap();
            app.tick_receiver();
            assert!(recording.launch_specs().is_empty());
            assert_held_phase(&mut app, preparing, false);
            std::fs::rename(retained, path).unwrap();
            app.tick_receiver();
            if !preparing {
                join_preparation(&mut app, true, false);
                app.tick_receiver();
            }
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while app.receiver.has_issued_receiver() {
                assert!(std::time::Instant::now() < deadline);
                app.tick_receiver();
                std::thread::yield_now();
            }
            assert!(app.receiver.active_durable_run().is_some());
            assert_eq!(recording.launch_specs().len(), 1, "{kind:?}");
            app.shutdown_receiver_runtime();
        }
    }
}

#[test]
fn lost_record_holds_recovery_preparation_without_losing_cleanup_custody() {
    for preparing in [false, true] {
        let temporary = tempfile::tempdir().unwrap();
        let mut fixture = DueRecoveryFixture::new(&temporary);
        let app = &mut fixture.app;
        let mine = attach_ownership(app, &temporary);
        app.brain.use_real_async_workers_for_test();
        let recording = TransportRecording::default();
        app.brain.replace_receiver_transport(recording.transport());
        app.tick_receiver();
        join_preparation(app, false, true);
        if preparing {
            app.tick_receiver();
            join_preparation(app, true, true);
        }
        let path = &mine.record_file().path;
        let retained = path.with_extension("retained");
        std::fs::rename(path, &retained).unwrap();
        app.tick_receiver();
        assert!(recording.launch_specs().is_empty());
        assert_held_phase(app, preparing, true);
        std::fs::rename(retained, path).unwrap();
        app.tick_receiver();
        if !preparing {
            join_preparation(app, true, true);
            app.tick_receiver();
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.receiver.has_issued_receiver() {
            assert!(std::time::Instant::now() < deadline);
            app.tick_receiver();
            std::thread::yield_now();
        }
        assert!(app.receiver.active_durable_run().is_some());
        assert_eq!(recording.launch_specs().len(), 1);
        app.shutdown_receiver_runtime();
    }
}

#[test]
fn recovery_receiver_waits_for_startup_recovery_before_claiming() {
    let temporary = tempfile::tempdir().unwrap();
    let mut fixture = DueRecoveryFixture::new(&temporary);
    let mine = attach_ownership(&mut fixture.app, &temporary);
    let (work, finish) = OwnershipWork::waiting_for_test(mine);
    fixture.app.services.set_ownership_work_for_test(work);
    let recording = TransportRecording::default();
    fixture
        .app
        .brain
        .replace_receiver_transport(recording.transport());
    fixture.app.tick_receiver();
    assert!(recording.launch_specs().is_empty());
    let owner: Option<String> = rusqlite::Connection::open(fixture.app.context.state_db_path())
        .unwrap()
        .query_row(
            "SELECT claim_owner FROM receiver_jobs WHERE job_id = ?1",
            [fixture.accepted.job_id().to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert!(owner.is_none());
    finish.send(()).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !fixture.app.services.ownership_recovered() {
        assert!(std::time::Instant::now() < end);
        fixture.app.tick_ownership();
        std::thread::yield_now();
    }
    fixture.app.tick_receiver();
    assert_eq!(recording.launch_specs().len(), 1);
}
