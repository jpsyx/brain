use super::*;
use crate::tui::app_manual_session::MainHistoryState;

#[test]
fn reserved_main_rotation_before_adoption_preserves_the_exact_new_reservation_until_quit() {
    for kind in AgentKind::ALL {
        rotation(kind, Evidence::Exact);
    }
}

#[test]
fn rotated_reservation_with_wrong_nonce_or_pid_cannot_retarget_or_release_a_lock() {
    for evidence in [Evidence::WrongNonce, Evidence::WrongPid] {
        rotation(AgentKind::Pi, evidence);
    }
}

#[derive(Clone, Copy)]
enum Evidence {
    Exact,
    WrongNonce,
    WrongPid,
}

fn rotation(kind: AgentKind, evidence: Evidence) {
    use crate::ownership::{
        model::{BindingReceipt, LaunchState, NativeConversation},
        schema::Record,
        test_support::BOOT,
    };
    use std::os::unix::fs::PermissionsExt as _;
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, kind);
    let first = TransportRecording::default();
    let settled = prepare(&mut app, true, first.transport());
    app.dispatch_authorized_pending_launch(settled);
    app.drain_pending_launches_for_test();
    let scope = app.manual_session_scope();
    let bound = app
        .services
        .locked_session_for_instance(app.brain.instance(), &scope)
        .unwrap();
    let _claude = (kind == AgentKind::Claude)
        .then(|| ClaudeTranscript::create(app.context.workspace().root(), &bound));
    let sessions = temporary.path().join("codex-sessions");
    std::fs::create_dir(&sessions).unwrap();
    std::fs::write(
        sessions.join(format!("rollout-2026-12-29T00-00-00-{bound}.jsonl")),
        "{}\n",
    )
    .unwrap();
    let _codex = (kind == AgentKind::Codex)
        .then(|| crate::agent::override_codex_sessions_dir_for_test(&sessions));
    let _pi = (kind == AgentKind::Pi).then(|| PiSession::create(&temporary, &bound));
    assert!(app.close_main_session());
    assert!(matches!(
        app.brain.main_history(),
        MainHistoryState::Reserved(_)
    ));

    let second = TransportRecording::default();
    let settled = prepare(&mut app, true, second.transport());
    let Ok(crate::tui::state::PendingLaunchOutcome::Manual(ref manual)) = settled.outcome else {
        panic!("manual preparation expected")
    };
    assert_eq!(manual.resumed_session_id.as_deref(), Some(bound.as_str()));
    let target = settled.target.clone();
    let handle = app.brain.projected_handles()[0];
    let nonce = owned_launches(&temporary)
        .into_iter()
        .find(|launch| launch.state == LaunchState::Claimed)
        .unwrap()
        .launch_nonce;
    second.fail_next_shutdown("still running");
    app.dispatch_authorized_pending_launch(settled);
    custody::wait_until_unread(&app, &target);
    let mut machine = Record::open(&mine.home().path, BOOT).unwrap();
    let conversation = NativeConversation {
        frontend: kind,
        native_id: "rotated-reservation".to_owned(),
    };
    machine.add_claim(&conversation, &nonce).unwrap();
    let snapshot = machine.launch(&nonce).unwrap().unwrap().launch;
    let proof = BindingReceipt {
        tui_id: mine.tui_id(),
        launch_nonce: nonce.clone(),
        conversation: conversation.clone(),
        revision: snapshot.revision,
    };
    assert!(
        machine
            .settle_rotation(mine.tui_id(), &snapshot, &proof)
            .unwrap()
    );
    let db = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
    db.execute_batch(
        "PRAGMA defer_foreign_keys=ON; BEGIN IMMEDIATE;
         UPDATE brain_sessions SET agent_session_id='rotated-reservation', source='startup';
         UPDATE manual_sessions SET agent_session_id='rotated-reservation'; COMMIT;",
    )
    .unwrap();
    if matches!(evidence, Evidence::WrongPid) {
        assert_eq!(
            db.execute("UPDATE brain_sessions SET locked_pid = 8152", [])
                .unwrap(),
            1
        );
    }
    let bundle = std::fs::read_dir(app.context.workspace().paths().launches_dir())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let receipt = bundle.join("lifecycle/binding-receipt.json");
    std::fs::write(
        &receipt,
        serde_json::json!({
            "schema_version":1, "tui_id":mine.tui_id().to_string(),
            "launch_nonce":if matches!(evidence, Evidence::WrongNonce) { "wrong" } else { nonce.as_str() },
            "frontend":kind.as_str(), "session_id":"rotated-reservation", "revision":proof.revision
        })
        .to_string(),
    )
    .unwrap();
    std::fs::set_permissions(&receipt, std::fs::Permissions::from_mode(0o600)).unwrap();

    app.close_session_target(CloseTarget::Tab(handle));
    app.poll_pending_launches();
    assert!(app.brain.has_retained_failed(&target));
    assert!(machine.owner_of(&conversation).unwrap().is_some());
    assert_eq!(second.shutdowns(), 1);
    app.poll_pending_launches();
    assert_eq!(second.shutdowns(), 2);
    let MainHistoryState::Reserved(reservation) = app.brain.main_history() else {
        panic!("reserved reopen must keep its reservation")
    };
    if !matches!(evidence, Evidence::Exact) {
        assert_eq!(reservation.record.agent_session.as_str(), bound);
        assert!(app.release_manual_session_locks().is_err());
        let pid: i32 = db.query_row("SELECT locked_pid FROM brain_sessions WHERE agent_session_id='rotated-reservation'", [], |row| row.get(0)).unwrap();
        assert_eq!(
            pid,
            if matches!(evidence, Evidence::WrongPid) {
                8152
            } else {
                i32::try_from(std::process::id()).unwrap()
            }
        );
        assert!(mine.leave().unwrap().is_empty());
        return;
    }
    assert_eq!(
        reservation.record.agent_session.as_str(),
        "rotated-reservation"
    );
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope)
            .as_deref(),
        Some("rotated-reservation")
    );
    assert_eq!(reservation.ownership_nonce.as_deref(), Some(nonce.as_str()));
    let owner = machine
        .owner_of(&conversation)
        .unwrap()
        .expect("rotated machine claim");
    assert_eq!(owner.launch.state, LaunchState::Reserved);
    assert_eq!(owner.launch.launch_nonce, nonce);
    assert!(app.shutdown_agent_controllers().is_empty());
    app.release_manual_session_locks()
        .expect("quit must release the rotated reservation exactly");
    assert!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope)
            .is_none()
    );
    assert!(mine.leave().unwrap().is_empty());
    assert!(machine.owner_of(&conversation).unwrap().is_none());
}
