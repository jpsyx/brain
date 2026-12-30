//! The receiver on a v2 workspace (plan unit M5.7, design 4.10 receiver
//! row): a claimed run asks the runner for one remote check and starts on
//! local state once that check lands or three seconds pass, and a finished
//! answer asks for a publish without ever waiting on it. With a fake engine
//! and the injected clock; a legacy workspace keeps its old gate.

use brain_sync::client::{Phase, RequestArgs, RequestKind};

use super::receiver_durable_answer_cleanup::{answer_fixture, job_state};
use super::receiver_durable_support::publish_valid_completion;
use super::receiver_sync::{TestReceiverSyncRuntime, configure_receiver_sync};
use super::sync_support::{
    FakeEngine, FakeModeSource, accept, following_app, idle_status, launched, poll, running_status,
    v2_app,
};
use super::*;
use crate::tui::sync_engine::{Outgoing, Routing, SyncMode};

use crate::state::ReceiverJobState;

const TICK: std::time::Duration = std::time::Duration::from_millis(250);

/// A receiving app bound to a fake engine whose last check was at 1 s.
fn v2_receiver(temporary: &tempfile::TempDir) -> (App, FakeEngine, TestReceiverSyncRuntime) {
    let (mut app, engine) = v2_app(temporary);
    app.receiver.record_intent(true);
    let clock = TestReceiverSyncRuntime::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    app.services.bind_sync_engine();
    engine.set_status(checked_at(1_000));
    (app, engine, clock)
}

fn checked_at(last_check_ms: i64) -> brain_sync::client::Status {
    let mut status = idle_status();
    status.last_check_ms = Some(last_check_ms);
    status
}

#[test]
fn the_first_call_submits_exactly_one_discover() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let (mut app, engine, clock) = v2_receiver(&temporary);
    let (db, accepted, _transport) = accept(&mut app, "work on fresh state");

    app.tick_receiver();
    clock.advance(TICK);
    app.tick_receiver();

    assert_eq!(
        engine.submitted(),
        [(RequestKind::Discover, RequestArgs::default())]
    );
    assert_eq!(job_state(&db, accepted.job_id()), ReceiverJobState::Claimed);
    assert!(launched(&app).is_empty(), "the check has not landed yet");
    assert!(clock.launches().is_empty(), "no legacy pull is started");
    assert!(app.status.flash().is_none(), "freshness shows no flash");

    engine.set_status(checked_at(2_000));
    clock.advance(TICK);
    app.tick_receiver();

    assert_eq!(launched(&app), [accepted.job_id()]);
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert!(app.status.flash().is_none());
}

#[test]
fn a_run_starts_on_local_state_when_no_check_lands_within_three_seconds() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let (mut app, engine, clock) = v2_receiver(&temporary);
    let mut applying = checked_at(2_000);
    applying.phase = Phase::Applying;
    let (_db, accepted, _transport) = accept(&mut app, "start anyway");

    app.tick_receiver();
    engine.set_status(applying);
    clock.advance(std::time::Duration::from_millis(2_750));
    app.tick_receiver();
    assert!(launched(&app).is_empty(), "still applying the new check");

    clock.advance(TICK);
    app.tick_receiver();

    assert_eq!(launched(&app), [accepted.job_id()]);
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert!(app.status.flash().is_none());
}

#[test]
fn a_failed_discover_request_starts_the_run_at_once() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let (mut app, engine, _clock) = v2_receiver(&temporary);
    engine.0.lock().unwrap().failing = true;
    let (_db, accepted, _transport) = accept(&mut app, "the ledger is busy");

    app.tick_receiver();

    assert_eq!(launched(&app), [accepted.job_id()]);
    assert!(app.status.flash().is_none());
}

#[test]
fn a_job_given_back_during_its_check_asks_again_when_it_is_claimed_again() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let (mut app, engine, clock) = v2_receiver(&temporary);
    let _ownership = super::attach_ownership(&mut app, &temporary);
    let (_db, _accepted, _transport) = accept(&mut app, "check me twice");
    app.tick_receiver();

    app.receiver.set_server_registered(false);
    clock.advance(TICK);
    app.tick_receiver();
    app.receiver.set_server_registered(true);
    clock.advance(TICK);
    app.tick_receiver();

    assert_eq!(
        engine.kinds(),
        [RequestKind::Discover, RequestKind::Discover]
    );
    assert!(launched(&app).is_empty(), "the second check has not landed");
}

/// True while the durable answer cleanup of `job` is still recorded.
fn cleanup_recorded(app: &App, job: crate::state::ReceiverJobId) -> bool {
    rusqlite::Connection::open(app.context.state_db_path())
        .expect("open receiver state")
        .query_row(
            "SELECT COUNT(*) FROM receiver_answer_cleanups WHERE job_id = ?1",
            [job.to_string()],
            |row| row.get::<_, i64>(0),
        )
        .expect("count answer cleanups")
        > 0
}

#[test]
fn cleanup_submits_a_publish_and_survives_its_failure() {
    for failing in [false, true] {
        let (_temporary, mut app, db, first, _second, transport) = answer_fixture();
        let engine = FakeEngine::default();
        engine.0.lock().unwrap().failing = failing;
        app.services.replace_sync_engine(Box::new(engine.clone()));
        app.services.bind_sync_engine();
        publish_valid_completion(&app, "answer with a publish");

        app.tick_receiver();

        let publishes: Vec<_> = engine
            .submitted()
            .into_iter()
            .filter(|(kind, _)| *kind == RequestKind::Publish)
            .collect();
        let expected = if failing {
            Vec::new()
        } else {
            vec![(RequestKind::Publish, RequestArgs::default())]
        };
        assert_eq!(publishes, expected, "failing={failing}");
        assert!(
            !cleanup_recorded(&app, first.job_id()),
            "failing={failing}: the cleanup finished instead of waiting for sync"
        );
        assert!(
            job_state(&db, first.job_id()) == ReceiverJobState::AnswerReady,
            "failing={failing}: the publish changed the durable job state"
        );
        assert!(
            transport.shutdowns() == 1,
            "failing={failing}: controller shutdown count was wrong"
        );
    }
}

#[test]
fn a_legacy_workspace_keeps_the_old_gate() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let (mut app, engine) = v2_app(&temporary);
    app.receiver.record_intent(true);
    configure_receiver_sync(&app);
    let clock = TestReceiverSyncRuntime::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    let (db, accepted, _transport) = accept(&mut app, "wait for the legacy pull");

    app.tick_receiver();
    clock.advance(std::time::Duration::from_secs(4));
    app.tick_receiver();

    assert_eq!(clock.launches(), [crate::sync::args::Direction::Pull]);
    assert_eq!(job_state(&db, accepted.job_id()), ReceiverJobState::Claimed);
    assert!(
        launched(&app).is_empty(),
        "the legacy gate waits past three seconds for its pull"
    );

    clock.finish_pull();
    app.tick_receiver();

    assert_eq!(launched(&app), [accepted.job_id()]);
    assert!(engine.kinds().is_empty(), "nothing asks the v2 engine");
}

/// A job waiting on the legacy gate when protocol 2 arrives starts at once
/// on local state while the legacy sync finishes, with no error flash and no
/// second legacy pull; the engine starts once that sync is gone (M7.6 B2,
/// review I2).
#[test]
fn a_legacy_wait_starts_on_local_state_when_protocol_2_arrives() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let (mut app, engine) = v2_app(&temporary);
    app.receiver.record_intent(true);
    configure_receiver_sync(&app);
    let clock = TestReceiverSyncRuntime::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    let source = FakeModeSource::default();
    app.services
        .replace_sync_mode_source(Box::new(source.clone()));
    source.answer(SyncMode::Legacy);
    app.start_sync_routing();
    engine.set_status(checked_at(1_000));
    let (_db, accepted, _transport) = accept(&mut app, "work on fresh state");
    app.tick_receiver();
    assert!(
        app.receiver.sync_gate_is_armed(),
        "the legacy gate waits for its pull"
    );
    assert_eq!(clock.launches(), [crate::sync::args::Direction::Pull]);
    clock.set_live(Some("pull"));

    source.answer(SyncMode::Engine);
    poll(&mut app, &clock);
    clock.advance(TICK);
    app.tick_receiver();

    assert_eq!(launched(&app), [accepted.job_id()]);
    assert!(
        engine.kinds().is_empty(),
        "no runner beside the legacy pull"
    );
    assert_eq!(clock.launches().len(), 1, "no second legacy pull");
    assert!(app.status.flash().is_none());

    clock.set_live(None);
    poll(&mut app, &clock);
    assert_eq!(
        engine.kinds(),
        [RequestKind::Discover],
        "the engine starts after it"
    );
}

/// While the runner drains, a claimed run starts at once on local state:
/// no legacy pull may start while the runner can still write the tree, and
/// the engine is no longer asked (M7.6 B2).
#[test]
fn a_claimed_run_starts_at_once_while_the_runner_drains() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let (mut app, engine, source, clock) = following_app(&temporary);
    app.receiver.record_intent(true);
    configure_receiver_sync(&app);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    engine.set_status(running_status());
    source.answer(SyncMode::Legacy);
    poll(&mut app, &clock);
    let (_db, accepted, _transport) = accept(&mut app, "start without waiting");

    app.tick_receiver();

    assert_eq!(launched(&app), [accepted.job_id()]);
    assert_eq!(
        engine.kinds(),
        [RequestKind::Discover],
        "only the startup check"
    );
    assert!(clock.launches().is_empty(), "no legacy pull while draining");
    assert!(app.status.flash().is_none());
}

/// A job waiting for the engine's check when sync is switched off starts
/// on local state at its next tick (M7.6 B2).
#[test]
fn a_claimed_run_starts_on_local_state_when_sync_is_switched_off() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let (mut app, engine, source, clock) = following_app(&temporary);
    app.receiver.record_intent(true);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    engine.set_status(checked_at(1_000));
    let (_db, accepted, _transport) = accept(&mut app, "wait for the engine");
    app.tick_receiver();
    assert!(launched(&app).is_empty(), "waiting for the check");

    source.answer(SyncMode::Off);
    poll(&mut app, &clock);
    clock.advance(TICK);
    app.tick_receiver();

    assert_eq!(launched(&app), [accepted.job_id()]);
    assert!(app.status.flash().is_none());
}

/// While either engine drains, a finished answer starts no sync beside it:
/// no legacy push and no publish request, which would start a runner. The
/// next engine's first pass carries the answer's files (deviation D12).
#[test]
fn cleanup_starts_no_sync_while_an_engine_drains() {
    for (outgoing, then) in [
        (Outgoing::Engine, SyncMode::Legacy),
        (Outgoing::Legacy, SyncMode::Engine),
    ] {
        let (_temporary, mut app, _db, _first, _second, _transport) = answer_fixture();
        configure_receiver_sync(&app);
        let clock = TestReceiverSyncRuntime::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let engine = FakeEngine::default();
        app.services.replace_sync_engine(Box::new(engine.clone()));
        app.services
            .set_sync_routing(Routing::Draining { outgoing, then });
        publish_valid_completion(&app, "answer while draining");

        app.tick_receiver();

        assert!(
            !clock
                .launches()
                .contains(&crate::sync::args::Direction::Push),
            "{outgoing:?}: {:?}",
            clock.launches()
        );
        assert!(
            engine.kinds().is_empty(),
            "{outgoing:?}: {:?}",
            engine.kinds()
        );
    }
}
