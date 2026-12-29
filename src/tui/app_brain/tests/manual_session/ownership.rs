use super::*;
use crate::ownership::model::{LaunchState, SessionRole};

mod claim_storage;
mod pending_rename;

#[test]
fn main_records_every_frontend_and_reserves_until_runtime_shutdown() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir_in("/tmp").unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        app.brain
            .replace_brain_transport(TransportRecording::default().transport());
        assert!(app.open_or_focus_brain(None));
        let rows = owned_launches(&temporary);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (
                rows[0].role,
                rows[0].tab_title.as_str(),
                rows[0].frontend,
                rows[0].state
            ),
            (SessionRole::Main, "Brain", kind, LaunchState::Spawning)
        );
        assert_eq!(rows[0].native_id.is_some(), kind != AgentKind::Codex);
        app.close_main_session();
        assert_eq!(owned_launches(&temporary)[0].state, LaunchState::Reserved);
        let mut runtime = crate::tui::runtime::TuiRuntime::for_test(app, temporary.path()).unwrap();
        runtime.shutdown().unwrap();
        assert!(owned_launches(&temporary).is_empty());
        assert!(
            crate::ownership::schema::Record::open(
                &mine.home().path,
                crate::ownership::test_support::BOOT
            )
            .unwrap()
            .contents()
            .unwrap()
            .tuis
            .is_empty()
        );
    }
}

#[test]
fn fresh_main_releases_the_closed_conversation() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, _mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let first = owned_launches(&temporary)[0].native_id.clone();
    app.close_main_session();
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let rows = owned_launches(&temporary);
    assert_eq!(rows.len(), 1);
    assert_ne!(rows[0].native_id, first);
}

#[test]
fn additional_rename_and_close_update_the_machine_record_for_every_frontend() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir_in("/tmp").unwrap();
        let (mut app, _mine) = test_app_with_ownership(&temporary, kind);
        // Config refresh must preserve the ownership context.
        app.context = app.context.replacing_config(app.context.config().clone());
        app.brain
            .replace_manual_transport(TransportRecording::default().transport());
        app.start_manual_session(name("Taxes"));
        let tab = active_additional(&app);
        let rows = owned_launches(&temporary);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].role, rows[0].tab_title.as_str(), rows[0].frontend),
            (SessionRole::Additional, "Taxes", kind)
        );
        assert_eq!(rows[0].native_id.is_some(), kind != AgentKind::Codex);
        app.rename_manual_session(tab, &name("Accounts")).unwrap();
        assert_eq!(owned_launches(&temporary)[0].tab_title, "Accounts");
        app.close_manual_session(tab);
        assert!(owned_launches(&temporary).is_empty());
    }
}

#[test]
fn reserved_main_reopen_failure_releases_machine_claim_but_keeps_exact_db_reservation() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, _mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let bound = owned_launches(&temporary)[0].native_id.clone().unwrap();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &bound);
    app.close_main_session();
    let failing = TransportRecording::default();
    failing.fail_next_spawn("simulated spawn error");
    app.brain.replace_brain_transport(failing.transport());
    app.open_or_focus_brain(None);
    assert!(owned_launches(&temporary).is_empty());
    assert!(matches!(
        app.brain.main_history(),
        crate::tui::app_manual_session::MainHistoryState::Reserved(_)
    ));
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &interactive_scope(&app)),
        Some(bound.clone())
    );
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let rows = owned_launches(&temporary);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].native_id.as_deref(), Some(bound.as_str()));
}

#[test]
fn unavailable_record_prevents_actual_manual_spawn() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    std::fs::remove_dir_all(crate::ownership::schema::ownership_dir(&mine.home().path)).unwrap();
    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());
    app.open_or_focus_brain(None);
    assert!(recording.launch_specs().is_empty());
    assert!(
        app.status
            .error()
            .unwrap_or_default()
            .contains("restart this computer")
    );
}

#[test]
fn actual_reserved_main_collision_names_the_owner_without_leaking_into_logs() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let bound = owned_launches(&temporary)[0].native_id.clone().unwrap();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &bound);
    app.close_main_session();
    mine.release_reserved_main().unwrap();
    let elsewhere = crate::ownership::test_support::ownership(
        &mine.home().path,
        "brain",
        true,
        std::process::id(),
    );
    let _lease = elsewhere
        .claim(crate::ownership::handle::LaunchIdentity {
            nonce: uuid::Uuid::new_v4().to_string(),
            instance_id: None,
            tab_title: "PRIVATE-ACCOUNTS".to_owned(),
            role: SessionRole::Additional,
            frontend: AgentKind::Claude,
            native_id: Some(bound),
        })
        .unwrap();
    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());
    let logs = crate::logging::capture_logs(|| {
        app.open_or_focus_brain(None);
    });
    assert!(recording.launch_specs().is_empty());
    assert!(
        app.status
            .error()
            .unwrap()
            .contains("already open in brain, tab PRIVATE-ACCOUNTS")
    );
    assert!(
        !logs.iter().any(|line| line.contains("PRIVATE-ACCOUNTS")),
        "{logs:?}"
    );
    assert_eq!(owned_launches(&temporary).len(), 1);
}

pub(super) mod recovery;
