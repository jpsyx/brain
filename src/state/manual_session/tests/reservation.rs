use super::*;
use crate::agent::SessionStore;
use crate::state::manual_session::store::MainReservation;

#[test]
fn ordinary_claim_rejects_locked_main_while_reuse_reserved_main_validates_every_field() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("state.db");
    let scope = interactive_scope();
    let ws_id = scope.workspace_id().to_string();
    let actor_id = scope.actor().user_id().as_str();
    let db1 = Db::open_path_with_legacy_identity(&db_path, &ws_id, actor_id).unwrap();
    let db2 = Db::open_path_with_legacy_identity(&db_path, &ws_id, actor_id).unwrap();

    let main_rec = record("main-1", "native-main-1", "Brain", 0, ManualSessionRole::Main);
    db1.register_fresh_manual_session(&main_rec, 4242, &scope)
        .expect("register locked Main");

    // Ordinary claim rejects even the same PID when Main is locked.
    assert!(
        !SessionStore::claim(&db2, &main_rec.agent_session, "main-1", 4242, &scope).unwrap(),
        "ordinary claim must stay null-lock-only even for the same PID"
    );

    // Exact reservation succeeds across a second connection (same workspace UUID).
    let exact = MainReservation::new(main_rec.clone(), scope.clone(), 4242, 7);
    assert!(db2.reuse_reserved_main(&exact).unwrap());

    // Mismatched workspace UUID fails without mutating rows.
    let mut wrong_ws = exact.clone();
    wrong_ws.scope = SessionScope::new(
        scope.agent_kind(),
        crate::workspace::WorkspaceId::new(),
        scope.actor().clone(),
    );
    assert!(!db2.reuse_reserved_main(&wrong_ws).unwrap());

    // Mismatched frontend kind fails.
    let mut wrong_kind = exact.clone();
    wrong_kind.scope = SessionScope::new(
        AgentKind::Codex,
        scope.workspace_id(),
        scope.actor().clone(),
    );
    assert!(!db2.reuse_reserved_main(&wrong_kind).unwrap());

    // Mismatched PID or zero PID fails.
    let mut wrong_pid = exact.clone();
    wrong_pid.pid = 9999;
    assert!(!db2.reuse_reserved_main(&wrong_pid).unwrap());
    wrong_pid.pid = 0;
    assert!(!db2.reuse_reserved_main(&wrong_pid).unwrap());

    // Mismatched native ID fails.
    let mut wrong_native = exact.clone();
    wrong_native.record.agent_session = AgentSession::new("other-native").unwrap();
    assert!(!db2.reuse_reserved_main(&wrong_native).unwrap());

    // Mismatched manual ID fails.
    let mut wrong_manual_id = exact.clone();
    wrong_manual_id.record.id = ManualSessionId::parse("main-other").unwrap();
    assert!(!db2.reuse_reserved_main(&wrong_manual_id).unwrap());

    // Mismatched role fails.
    let mut wrong_role = exact.clone();
    wrong_role.record.role = ManualSessionRole::Additional;
    assert!(!db2.reuse_reserved_main(&wrong_role).unwrap());

    // Exact reservation still holds after all rejected probes.
    assert!(db2.reuse_reserved_main(&exact).unwrap());
    assert_eq!(db1.manual_sessions(&scope).unwrap(), vec![main_rec]);
}

#[test]
fn dormant_additional_removal_requires_free_lock_and_compacts_later_positions() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("state.db");
    let scope = interactive_scope();
    let ws_id = scope.workspace_id().to_string();
    let actor_id = scope.actor().user_id().as_str();
    let db = Db::open_path_with_legacy_identity(&db_path, &ws_id, actor_id).unwrap();

    let main_rec = record("main-1", "native-main", "Brain", 0, ManualSessionRole::Main);
    let add1 = record("add-1", "native-add-1", "Alpha", 1, ManualSessionRole::Additional);
    let add2 = record("add-2", "native-add-2", "Beta", 2, ManualSessionRole::Additional);
    db.register_fresh_manual_session(&main_rec, 100, &scope).unwrap();
    db.register_fresh_manual_session(&add1, 100, &scope).unwrap();
    db.register_fresh_manual_session(&add2, 100, &scope).unwrap();

    // Locked Additional cannot be removed as dormant.
    assert!(
        !db.remove_dormant_additional_mapping(&add1.id, &add1.agent_session, &scope)
            .unwrap()
    );

    // Release add1 -> dormant removal succeeds and compacts add2 to position 1.
    db.release_manual_session(&add1.id, &scope).unwrap();
    assert!(
        db.remove_dormant_additional_mapping(&add1.id, &add1.agent_session, &scope)
            .unwrap()
    );
    let remaining = db.manual_sessions(&scope).unwrap();
    assert_eq!(remaining.len(), 2);
    assert_eq!(remaining[1].id, add2.id);
    assert_eq!(remaining[1].position, 1);

    // MainCannotClose remains enforced on destructive close_manual_session.
    assert!(db.close_manual_session(&main_rec.id, &scope).is_err());
}
