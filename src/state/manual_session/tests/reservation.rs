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

#[test]
fn task8_claim_and_checked_mutators_enforce_strict_free_row_and_exact_pid_ownership() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("state.db");
    let scope = interactive_scope();
    let ws_id = scope.workspace_id().to_string();
    let actor_id = scope.actor().user_id().as_str();
    let db1 = Db::open_path_with_legacy_identity(&db_path, &ws_id, actor_id).unwrap();
    let db2 = Db::open_path_with_legacy_identity(&db_path, &ws_id, actor_id).unwrap();

    let main_rec = record("main-1", "native-main", "Brain", 0, ManualSessionRole::Main);
    let add1 = record("add-1", "native-add-1", "Alpha", 1, ManualSessionRole::Additional);
    db1.register_fresh_manual_session(&main_rec, 100, &scope).unwrap();
    db1.register_fresh_manual_session(&add1, 100, &scope).unwrap();

    // claim_saved_manual_session strictly refuses an already-locked row, even for the SAME PID!
    assert!(
        db2.claim_saved_manual_session(&main_rec.id, &main_rec.agent_session, 100, &scope)
            .unwrap()
            .is_none(),
        "claim_saved_manual_session must never relax general free-row claim semantics for locked same-PID rows"
    );

    // Checked mutators refuse wrong PID or wrong expected session.
    let replacement = AgentSession::new("native-add-new").unwrap();
    let wrong_session = AgentSession::new("wrong-native").unwrap();
    assert!(
        db2.replace_manual_session_checked(
            &add1.id,
            &add1.agent_session,
            999,
            &replacement,
            200,
            &scope,
        )
        .is_err()
    );
    assert!(
        db2.replace_manual_session_checked(
            &add1.id,
            &wrong_session,
            100,
            &replacement,
            200,
            &scope,
        )
        .is_err()
    );
    assert!(
        db2.release_manual_session_checked(&add1.id, &add1.agent_session, 999, &scope)
            .is_err()
    );
    assert!(
        db2.close_manual_session_checked(&add1.id, &add1.agent_session, 999, &scope)
            .is_err()
    );

    // Exact PID release succeeds, then claim_saved_manual_session succeeds on the free row.
    db2.release_manual_session_checked(&add1.id, &add1.agent_session, 100, &scope)
        .unwrap();
    let claimed = db2
        .claim_saved_manual_session(&add1.id, &add1.agent_session, 200, &scope)
        .unwrap()
        .expect("claim free saved manual session");
    assert_eq!(claimed, add1);

    // Exact PID replace + close succeed.
    let replaced = db2
        .replace_manual_session_checked(
            &add1.id,
            &add1.agent_session,
            200,
            &replacement,
            200,
            &scope,
        )
        .unwrap();
    assert_eq!(replaced.agent_session, replacement);
    db2.close_manual_session_checked(&add1.id, &replacement, 200, &scope)
        .unwrap();

    // claim_and_attach_unmapped_recency refuses already-mapped or locked rows and succeeds on free unmapped rows.
    let unmapped_native = AgentSession::new("unmapped-free-1").unwrap();
    db1.register_fresh_manual_session(
        &record("tmp-seed", "unmapped-free-1", "Tmp", 1, ManualSessionRole::Additional),
        300,
        &scope,
    )
    .unwrap();
    db1.close_manual_session_checked(
        &ManualSessionId::parse("tmp-seed").unwrap(),
        &unmapped_native,
        300,
        &scope,
    )
    .unwrap();
    let attached = record("add-2", "unmapped-free-1", "Recovered", 1, ManualSessionRole::Additional);
    assert!(
        db2.claim_and_attach_unmapped_recency(&attached, 400, &scope)
            .unwrap()
    );
    // Second claim_and_attach on the now-mapped/locked row must return false.
    assert!(
        !db2.claim_and_attach_unmapped_recency(&attached, 401, &scope)
            .unwrap()
    );

    // rollback_fresh_main_session removes a never-started fresh Main row with exact PID.
    db2.rollback_fresh_main_session(&main_rec, 100, &scope)
        .unwrap();
    assert!(
        db2.manual_sessions(&scope)
            .unwrap()
            .iter()
            .all(|r| r.role != ManualSessionRole::Main)
    );

    // H2: detach_attached_manual_session removes ONLY the newly attached manual
    // mapping and releases locked_pid=NULL while preserving the pre-existing
    // brain_sessions row (whether its source was 'fresh' or 'startup').
    let pre_existing = record("main-h2", "preexisting-recency", "Brain", 0, ManualSessionRole::Main);
    db1.register_fresh_manual_session(&pre_existing, 500, &scope)
        .unwrap();
    db2.detach_attached_manual_session(&pre_existing, 500, &scope)
        .unwrap();
    assert!(
        db2.manual_sessions(&scope)
            .unwrap()
            .iter()
            .all(|r| r.id != pre_existing.id),
        "detach must remove the newly attached manual_sessions row"
    );
    assert!(
        db2.sessions_by_recency(&scope)
            .contains(&"preexisting-recency".to_owned()),
        "H2: detach must preserve the pre-existing resumable brain_sessions row"
    );
    assert_eq!(
        db2.locked_session_for_instance(pre_existing.id.as_str(), &scope),
        None
    );
}
