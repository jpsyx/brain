//! The TUI follows its workspace's sync binding (M7.6 B2): startup and
//! every change go through one planner. With a fake engine.

use brain_sync::client::RequestKind;

use super::sync_engine::v2_app;
use super::*;
use crate::tui::sync_engine::{LegacyRequest, SyncMode};

/// Writes `block` as the selected workspace's `sync` block.
pub(super) fn configure_sync(app: &App, block: serde_json::Value) {
    let name = app.context.workspace().name().clone();
    let store = &app.context.command().registry_store;
    let mut registry = RegistryStore::load_from(store.path()).unwrap();
    registry
        .workspaces
        .get_mut(&name)
        .unwrap()
        .env
        .insert("sync".to_owned(), block);
    store.replace(&registry).unwrap();
}

#[test]
fn a_legacy_startup_asks_the_runtime_for_the_legacy_services() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    configure_sync(&app, serde_json::json!({"enabled": true, "b2_bucket": "fixture"}));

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
    let (mut app, engine) = v2_app(&temporary);
    configure_sync(
        &app,
        serde_json::json!({"enabled": true, "b2_bucket": "fixture", "protocol": 2}),
    );

    assert_eq!(app.start_sync_routing(), SyncMode::Engine);

    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert_eq!(app.take_legacy_request(), None);
    assert!(app.status.triage_gate_is_armed());
}

#[test]
fn an_unconfigured_startup_starts_nothing() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);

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
