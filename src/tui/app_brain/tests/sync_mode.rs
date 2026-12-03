//! The TUI follows its workspace's sync binding (M7.6 B2): startup and
//! every change go through one planner. With a fake engine, a fake binding
//! source and the injected clock.

use brain_sync::client::RequestKind;

use super::receiver_sync::configure_receiver_sync;
use super::receiver_sync_engine::{accept, launched};
use super::sync_engine::{following_app, idle_status, running_status, v2_app};
use super::*;
use crate::tui::action::GlobalAction;
use crate::tui::modal_state::FlashKind;
use crate::tui::state::TriageGateBasis;
use crate::tui::sync_engine::{LegacyRequest, Routing, SyncMode};

/// One sync poll: the clock moves by the status poll and the tick runs.
pub(super) fn poll(app: &mut App, clock: &super::receiver_sync::TestReceiverSyncRuntime) {
    clock.advance(crate::tui::sync_engine::STATUS_POLL);
    app.status.set_sync_poll_deadline(app.services.monotonic_now());
    app.tick_sync_status();
}

#[test]
fn a_legacy_startup_asks_the_runtime_for_the_legacy_services() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, _clock) = following_app(&temporary);
    source.answer(SyncMode::Legacy);

    assert_eq!(app.start_sync_routing(), SyncMode::Legacy);

    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert_eq!(app.take_legacy_request(), None, "taken once");
    assert!(!app.services.sync_engine_bound());
    assert!(app.status.triage_gate_is_armed(), "the nudge waits for the startup pull");
    assert!(engine.kinds().is_empty());
}

#[test]
fn an_engine_startup_takes_the_lease_and_starts_nothing_legacy() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, _clock) = following_app(&temporary);
    source.answer(SyncMode::Engine);

    assert_eq!(app.start_sync_routing(), SyncMode::Engine);

    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert_eq!(app.take_legacy_request(), None);
    assert!(app.status.triage_gate_is_armed());
}

#[test]
fn an_unconfigured_startup_starts_nothing() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, _clock) = following_app(&temporary);
    source.answer(SyncMode::Off);

    assert_eq!(app.start_sync_routing(), SyncMode::Off);

    assert!(!app.services.sync_engine_bound());
    assert_eq!(app.take_legacy_request(), None);
    assert!(engine.kinds().is_empty());
}

#[test]
fn a_mid_session_start_arms_no_triage() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);

    app.route_sync_to(SyncMode::Engine, false);
    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert!(!app.status.triage_gate_is_armed(), "only startup arms the nudge");

    let other = tempfile::tempdir().unwrap();
    let (mut app, _engine) = v2_app(&other);
    app.route_sync_to(SyncMode::Legacy, false);
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert!(!app.status.triage_gate_is_armed());
}

#[test]
fn off_to_engine_mid_session_takes_the_lease_and_asks_for_one_check() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Off);
    app.start_sync_routing();

    source.answer(SyncMode::Engine);
    poll(&mut app, &clock);

    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.holds(), 1);
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert!(!app.status.triage_gate_is_armed(), "mid-session arms nothing");
    assert_eq!(app.take_legacy_request(), None);
}

#[test]
fn off_to_legacy_mid_session_asks_for_the_legacy_services() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Off);
    app.start_sync_routing();

    source.answer(SyncMode::Legacy);
    poll(&mut app, &clock);

    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert!(!app.services.sync_engine_bound());
    assert!(engine.kinds().is_empty());
}

#[test]
fn the_binding_is_read_at_most_once_per_status_poll() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Off);
    app.start_sync_routing();
    source.answer(SyncMode::Engine);

    app.status.set_sync_poll_deadline(app.services.monotonic_now());
    app.tick_sync_status();
    assert!(
        !app.services.sync_engine_bound(),
        "startup just read it; the next read is a poll away"
    );

    poll(&mut app, &clock);
    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
}

#[test]
fn legacy_to_engine_mid_session() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Legacy);
    app.start_sync_routing();
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert!(matches!(
        app.status.triage_gate_observation().map(|gate| gate.basis),
        Some(TriageGateBasis::Journal(_))
    ));
    app.receiver.arm_sync_gate(app.services.monotonic_now(), None, 1);

    source.answer(SyncMode::Engine);
    poll(&mut app, &clock);

    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.holds(), 1);
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Stop));
    assert!(!app.receiver.sync_gate_is_armed(), "the legacy gate is disarmed");
    assert!(
        matches!(
            app.status.triage_gate_observation().map(|gate| gate.basis),
            Some(TriageGateBasis::Engine { .. })
        ),
        "the journal never advances under v2, so the nudge waits on the engine"
    );
    assert!(!matches!(app.status.flash(), Some(FlashKind::Error(_))));
}

#[test]
fn legacy_to_off_releases_the_receiver_wait() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Legacy);
    app.start_sync_routing();
    let _ = app.take_legacy_request();
    app.receiver.arm_sync_gate(app.services.monotonic_now(), None, 1);

    source.answer(SyncMode::Off);
    poll(&mut app, &clock);

    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Stop));
    assert!(!app.receiver.sync_gate_is_armed());
    assert_eq!(app.services.sync_routing(), Routing::Steady(SyncMode::Off));
    assert!(engine.kinds().is_empty(), "nothing started");
}

#[test]
fn engine_to_legacy_drains_first() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    engine.set_status(running_status());

    source.answer(SyncMode::Legacy);
    poll(&mut app, &clock);

    assert_eq!(engine.released(), 1, "the lease is dropped");
    assert_eq!(engine.stops(), 1, "one stop request");
    assert_eq!(app.take_legacy_request(), None, "nothing legacy while the runner lives");
    assert_eq!(
        app.status.sync_status(),
        Some("↻ waiting for the new engine's runner to stop")
    );
    app.execute_global_action(GlobalAction::SyncBrainNow);
    assert!(matches!(
        app.status.flash(),
        Some(FlashKind::Info(text)) if text == "waiting for the new engine's runner to stop"
    ));
    assert_eq!(engine.kinds(), [RequestKind::Discover], "no request while draining");

    poll(&mut app, &clock);
    assert_eq!(app.take_legacy_request(), None, "still draining");
    assert_eq!(engine.stops(), 1, "asked once");

    engine.set_status(idle_status());
    poll(&mut app, &clock);
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert_eq!(app.services.sync_routing(), Routing::Steady(SyncMode::Legacy));
}

#[test]
fn engine_to_off_stops_the_engine_and_starts_nothing() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    let mut status = running_status();
    status.conflicts = 2;
    engine.set_status(status);
    poll(&mut app, &clock);
    assert!(app.status.persistent_warning().is_some(), "the engine's warning shows");

    source.answer(SyncMode::Off);
    poll(&mut app, &clock);

    assert_eq!(engine.released(), 1);
    assert_eq!(engine.stops(), 1);
    assert_eq!(app.services.sync_routing(), Routing::Steady(SyncMode::Off));
    assert_eq!(app.take_legacy_request(), None);
    assert!(app.status.persistent_warning().is_none(), "D16: the engine's warning goes");
}

/// A status that cannot be read keeps the drain waiting: the legacy
/// services never start on a guess while the runner may live.
#[test]
fn an_unreadable_status_keeps_the_drain_waiting() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    engine.set_status(running_status());
    source.answer(SyncMode::Legacy);
    poll(&mut app, &clock);
    engine.lose_status();

    poll(&mut app, &clock);

    assert_eq!(app.take_legacy_request(), None);
    assert_eq!(app.services.sync_routing(), Routing::Draining { then: SyncMode::Legacy });
}

/// What the drain's event loop saw, sent back from its thread.
struct DrainOutcome {
    stops: usize,
    /// The most status reads any one sync poll made.
    reads_per_poll: usize,
    routing: Routing,
    footer: Option<String>,
    launched: Vec<crate::state::ReceiverJobId>,
    accepted: crate::state::ReceiverJobId,
    legacy_requests: usize,
    legacy_pulls: usize,
}

/// Design 4.12 and spec 3.2 "While draining": nothing waits for the
/// stopping runner. With a runner that never exits, every stage the event
/// loop runs each tick returns, the drain asks once and reads the status at
/// most once per poll, a receiver message starts at once, "Sync brain now"
/// answers, and nothing legacy starts. The loop runs on its own thread
/// under a liveness bound, so a drain that waited fails by name.
#[test]
fn the_event_loop_waits_for_nothing_while_the_runner_drains() {
    const LIVENESS: std::time::Duration = std::time::Duration::from_secs(30);
    const POLLS: usize = 20;
    let (sender, receiver) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, engine, source, clock) = following_app(&temporary);
        app.receiver.record_intent(true);
        configure_receiver_sync(&app);
        source.answer(SyncMode::Engine);
        app.start_sync_routing();
        engine.set_status(running_status());
        source.answer(SyncMode::Legacy);
        poll(&mut app, &clock);
        let (_db, accepted, _transport) = accept(&mut app, "start during the drain");

        let mut reads_per_poll = 0;
        let mut legacy_requests = 0;
        for _ in 0..POLLS {
            app.tick_receiver();
            let before = engine.status_reads();
            poll(&mut app, &clock);
            reads_per_poll = reads_per_poll.max(engine.status_reads() - before);
            app.tick_triage_gate();
            app.execute_global_action(GlobalAction::SyncBrainNow);
            legacy_requests += usize::from(app.take_legacy_request().is_some());
        }
        let _ = sender.send(DrainOutcome {
            stops: engine.stops(),
            reads_per_poll,
            routing: app.services.sync_routing(),
            footer: app.status.sync_status().map(str::to_owned),
            launched: launched(&app),
            accepted: accepted.job_id(),
            legacy_requests,
            legacy_pulls: clock.launches().len(),
        });
    });
    let outcome = match receiver.recv_timeout(LIVENESS) {
        Ok(outcome) => outcome,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            panic!("the event loop waited for the draining runner")
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            std::panic::resume_unwind(worker.join().unwrap_err())
        }
    };

    assert_eq!(outcome.stops, 1, "asked once, never again");
    assert!(outcome.reads_per_poll <= 1, "{} reads in one poll", outcome.reads_per_poll);
    assert_eq!(outcome.routing, Routing::Draining { then: SyncMode::Legacy });
    assert_eq!(
        outcome.footer.as_deref(),
        Some("↻ waiting for the new engine's runner to stop")
    );
    assert_eq!(outcome.launched, [outcome.accepted], "the message started at once");
    assert_eq!(outcome.legacy_requests, 0, "no legacy service while the runner lives");
    assert_eq!(outcome.legacy_pulls, 0, "no legacy pull while the runner lives");
}
