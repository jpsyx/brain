use super::*;
use crate::manual_session::{ManualSessionName, ManualSessionRecord};

#[test]
fn superseded_admission_cannot_issue_a_spawn_even_if_the_preparation_is_still_authorized() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    let recording = TransportRecording::default();
    let settled = prepare(&mut app, true, recording.transport());
    let replacement = app
        .brain
        .admissions_mut()
        .advance_main_generation()
        .unwrap();
    app.dispatch_authorized_pending_launch(settled);
    app.drain_pending_launches_for_test();
    assert!(recording.launch_specs().is_empty());
    assert!(
        app.services
            .manual_sessions(&app.manual_session_scope())
            .unwrap()
            .is_empty()
    );
    assert_eq!(app.brain.projected_handles(), [replacement]);
    assert!(mine.leave().unwrap().is_empty());
}

#[test]
fn superseded_saved_main_must_stop_but_never_release_the_newer_registration() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let recording = TransportRecording::default();
        let initial = ManualSessionRecord::main(
            app.brain.main_manual_session_id().clone(),
            AgentSession::new("saved").unwrap(),
        );
        let scope = app.manual_session_scope();
        app.services
            .register_fresh_manual_session(&initial, 17, &scope)
            .unwrap();
        app.services
            .release_manual_session(&initial.id, &scope)
            .unwrap();
        let settled = prepare(&mut app, true, recording.transport());
        let target = settled.target.clone();
        app.dispatch_authorized_pending_launch(settled);
        custody::wait_until_unread(&app, &target);
        let replacement = app
            .brain
            .admissions_mut()
            .advance_main_generation()
            .unwrap();
        let db = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
        assert_eq!(
            db.execute(
                "UPDATE brain_sessions SET locked_pid=8152 WHERE locked_pid IS NOT NULL",
                []
            )
            .unwrap(),
            1
        );
        app.poll_pending_launches();
        assert_eq!(recording.shutdowns(), 1);
        assert!(app.brain.main_controller().is_none());
        assert_eq!(app.brain.projected_handles(), [replacement]);
        assert!(!app.brain.has_retained_cleanups());
        let count: usize = db
            .query_row(
                "SELECT COUNT(*) FROM brain_sessions WHERE locked_pid=8152",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "{kind:?}: newer registration released");
        assert!(mine.leave().unwrap().is_empty());
    }
}

#[test]
fn additional_rename_after_issue_follows_the_adopted_nonce_and_keeps_user_focus() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let recording = TransportRecording::default();
        let settled = prepare(&mut app, false, recording.transport());
        let handle = app.brain.projected_handles()[0];
        let BrainTab::Session(id) = handle.tab else {
            panic!("expected Additional")
        };
        app.dispatch_authorized_pending_launch(settled);
        let renamed = ManualSessionName::parse("Atlas", &["Brain".to_owned()]).unwrap();
        let result = app.rename_manual_session(id, &renamed);
        app.focus_tasks();
        app.drain_pending_launches_for_test();
        mine.maintain(|_| None).unwrap();
        let title = owned_launches(&temporary).remove(0).tab_title;
        let active = app.brain.active_controller(handle.tab).is_some();
        assert_eq!(app.shell.focus(), Panel::Tasks);
        app.close_session_target(CloseTarget::Tab(handle));
        assert!(mine.leave().unwrap().is_empty());
        result.unwrap();
        assert!(active);
        assert_eq!(title, "Atlas");
        assert_eq!(recording.launch_specs().len(), 1);
    }
}

#[test]
fn unread_bound_launch_releases_its_exact_hook_registration_after_confirmed_stop() {
    for kind in AgentKind::ALL {
        for main in [true, false] {
            bound_before_adoption(kind, main, true);
        }
    }
}

#[test]
fn mismatched_receipt_cannot_release_a_rotated_registration() {
    bound_before_adoption(AgentKind::Codex, true, false);
}

fn bound_before_adoption(kind: AgentKind, main: bool, matching: bool) {
    use std::os::unix::fs::PermissionsExt as _;
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, kind);
    let recording = TransportRecording::default();
    recording.fail_next_shutdown("group still live");
    let settled = prepare(&mut app, main, recording.transport());
    let target = settled.target.clone();
    let handle = app.brain.projected_handles()[0];
    let nonce = owned_launches(&temporary)[0].launch_nonce.clone();
    app.dispatch_authorized_pending_launch(settled);
    custody::wait_until_unread(&app, &target);

    let db = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
    let scope = app.manual_session_scope();
    let saved = app.services.manual_sessions(&scope).unwrap().remove(0);
    let native = if kind == AgentKind::Codex {
        db.execute_batch(
            "PRAGMA defer_foreign_keys=ON; BEGIN IMMEDIATE;
            UPDATE brain_sessions SET agent_session_id='bound-native';
            UPDATE manual_sessions SET agent_session_id='bound-native';
            COMMIT;",
        )
        .unwrap();
        "bound-native"
    } else {
        saved.agent_session.as_str()
    };
    db.execute("UPDATE brain_sessions SET source='startup'", [])
        .unwrap();
    let bundle = std::fs::read_dir(app.context.workspace().paths().launches_dir())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let receipt = bundle.join("lifecycle/binding-receipt.json");
    let proof = serde_json::json!({
        "schema_version":1, "tui_id":mine.tui_id().to_string(),
        "launch_nonce":if matching { nonce.as_str() } else { "foreign" },
        "frontend":kind.as_str(), "session_id":native,"revision":5
    });
    std::fs::write(&receipt, proof.to_string()).unwrap();
    std::fs::set_permissions(&receipt, std::fs::Permissions::from_mode(0o600)).unwrap();

    let locked = || -> usize {
        db.query_row(
            "SELECT COUNT(*) FROM brain_sessions WHERE locked_pid IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap()
    };
    app.close_session_target(CloseTarget::Tab(handle));
    app.poll_pending_launches();
    assert_eq!(locked(), 1);
    assert!(app.brain.has_retained_failed(&target));
    app.poll_pending_launches();
    assert_eq!(recording.shutdowns(), 2);
    assert_eq!(
        locked(),
        usize::from(!matching),
        "{kind:?} wrong binding cleanup"
    );
    let after = app.services.manual_sessions(&scope).unwrap().remove(0);
    assert_eq!(after.id, saved.id);
    assert_eq!(after.agent_session.as_str(), native);
    if matching {
        assert!(!app.brain.has_retained_cleanups());
        assert!(app.brain.projected_handles().is_empty());
    }
    assert!(mine.leave().unwrap().is_empty());
}

#[test]
fn a_different_authorized_pending_key_cannot_issue_the_same_generation() {
    use crate::tui::state::{PendingLaunchOutcome, PendingLaunchTarget};
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Pi);
    let recording = TransportRecording::default();
    let mut settled = prepare(&mut app, true, recording.transport());
    settled.target = PendingLaunchTarget::Additional("unrelated".to_owned());
    app.brain
        .schedule_admitted_pending_launch(settled.target.clone(), settled.generation, |_| {
            Ok(PendingLaunchOutcome::Unit)
        })
        .unwrap();
    app.dispatch_authorized_pending_launch(settled);
    app.drain_pending_launches_for_test();
    assert!(recording.launch_specs().is_empty());
    assert!(
        app.services
            .manual_sessions(&app.manual_session_scope())
            .unwrap()
            .is_empty()
    );
    assert!(mine.leave().unwrap().is_empty());
}

#[test]
fn a_later_live_main_on_the_same_handle_keeps_its_exact_registration_on_failed_stop_retry() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Pi);
    let recording = TransportRecording::default();
    recording.fail_next_shutdown("not stopped yet");
    let settled = prepare(&mut app, true, recording.transport());
    let target = settled.target.clone();
    let handle = app.brain.projected_handles()[0];
    app.dispatch_authorized_pending_launch(settled);
    custody::wait_until_unread(&app, &target);
    let scope = app.manual_session_scope();
    let before = app.services.manual_sessions(&scope).unwrap();
    let newer = TransportRecording::default();
    let controller =
        app.controller_for_transport(app.brain.interactive_actor().clone(), newer.transport());
    app.brain.install_main(controller);
    app.poll_pending_launches();
    assert!(app.brain.has_retained_failed(&target));
    app.poll_pending_launches();
    assert_eq!(recording.shutdowns(), 2);
    assert_eq!(newer.shutdowns(), 0);
    assert_eq!(app.brain.projected_handles(), [handle]);
    assert_eq!(
        app.brain.active_phase(handle.tab),
        Some(AdmissionPhase::Live)
    );
    assert_eq!(app.services.manual_sessions(&scope).unwrap(), before);
    assert!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope)
            .is_some()
    );
    assert!(app.shutdown_agent_controllers().is_empty());
    app.release_manual_session_locks().unwrap();
    assert!(mine.leave().unwrap().is_empty());
}

#[test]
fn canceled_fresh_additional_cleanup_survives_a_neighbor_compacting_its_position() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Pi);
    let first = TransportRecording::default();
    let settled = prepare(&mut app, false, first.transport());
    app.dispatch_authorized_pending_launch(settled);
    app.drain_pending_launches_for_test();
    let first_handle = app.brain.projected_handles()[0];

    let second = TransportRecording::default();
    let settled = prepare(&mut app, false, second.transport());
    let target = settled.target.clone();
    let second_handle = app.brain.projected_handles()[1];
    app.dispatch_authorized_pending_launch(settled);
    custody::wait_until_unread(&app, &target);
    app.close_session_target(CloseTarget::Tab(first_handle));
    app.close_session_target(CloseTarget::Tab(second_handle));
    app.poll_pending_launches();
    assert_eq!(second.shutdowns(), 1);
    assert!(
        !app.brain.has_retained_failed(&target),
        "presentation order stranded exact cleanup"
    );
    assert!(app.brain.projected_handles().is_empty());
    assert!(
        app.services
            .manual_sessions(&app.manual_session_scope())
            .unwrap()
            .is_empty()
    );
    assert!(mine.leave().unwrap().is_empty());
}
