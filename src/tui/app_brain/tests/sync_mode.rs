//! The TUI follows its workspace's sync binding (M7.6 B2): startup and
//! every change go through one planner. With a fake engine, a fake binding
//! source and the injected clock.

use brain_sync::client::RequestKind;

use super::sync_support::{following_app, poll, v2_app};
use crate::tui::modal_state::FlashKind;
use crate::tui::state::TriageGateBasis;
use crate::tui::sync_engine::{LegacyRequest, Routing, SyncMode};

#[test]
fn a_legacy_startup_asks_the_runtime_for_the_legacy_services() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, _clock) = following_app(&temporary);
    source.answer(SyncMode::Legacy);

    assert_eq!(app.start_sync_routing(), SyncMode::Legacy);

    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert_eq!(app.take_legacy_request(), None, "taken once");
    assert!(!app.services.sync_engine_bound());
    assert!(
        app.status.triage_gate_is_armed(),
        "the nudge waits for the startup pull"
    );
    assert_eq!(engine.kinds().len(), 0);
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
    assert_eq!(engine.kinds().len(), 0);
}

#[test]
fn a_mid_session_start_arms_no_triage() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);

    app.route_sync_to(SyncMode::Engine, false);
    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert!(
        !app.status.triage_gate_is_armed(),
        "only startup arms the nudge"
    );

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
    assert!(
        !app.status.triage_gate_is_armed(),
        "mid-session arms nothing"
    );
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
    assert_eq!(engine.kinds().len(), 0);
}

#[test]
fn the_binding_is_read_at_most_once_per_status_poll() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Off);
    app.start_sync_routing();
    source.answer(SyncMode::Engine);

    app.status
        .set_sync_poll_deadline(app.services.monotonic_now());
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
    app.receiver
        .arm_sync_gate(app.services.monotonic_now(), None, 1);

    source.answer(SyncMode::Engine);
    poll(&mut app, &clock);
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Stop));
    assert!(
        !app.receiver.sync_gate_is_armed(),
        "the legacy gate is disarmed"
    );
    assert_eq!(
        engine.holds(),
        0,
        "the engine waits one poll for the legacy sync"
    );
    poll(&mut app, &clock);

    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.holds(), 1);
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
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
    app.receiver
        .arm_sync_gate(app.services.monotonic_now(), None, 1);

    source.answer(SyncMode::Off);
    poll(&mut app, &clock);

    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Stop));
    assert!(!app.receiver.sync_gate_is_armed());
    poll(&mut app, &clock);
    assert_eq!(app.services.sync_routing(), Routing::Steady(SyncMode::Off));
    assert!(engine.kinds().is_empty(), "nothing started");
}

/// Every engine start drops a legacy receiver gate, whatever armed it, so
/// a claimed job never waits on a legacy pull under the engine (M7.6
/// review M3).
#[test]
fn every_engine_start_disarms_the_legacy_receiver_gate() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Off);
    app.start_sync_routing();
    app.receiver
        .arm_sync_gate(app.services.monotonic_now(), None, 1);

    source.answer(SyncMode::Engine);
    poll(&mut app, &clock);

    assert!(app.services.sync_engine_bound());
    assert!(!app.receiver.sync_gate_is_armed(), "mid-session");

    let other = tempfile::tempdir().unwrap();
    let (mut app, _engine) = v2_app(&other);
    app.receiver
        .arm_sync_gate(app.services.monotonic_now(), None, 1);
    app.start_sync_engine();
    assert!(!app.receiver.sync_gate_is_armed(), "at startup");
}
