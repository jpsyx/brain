use super::*;
use crate::state::manual_session::store::MainReservation;

#[test]
fn provisional_replacement_preserves_reserved_main_on_rollback_and_swaps_on_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("state.db");
    let scope = interactive_scope();
    let ws_id = scope.workspace_id().to_string();
    let actor_id = scope.actor().user_id().as_str();
    let db = Db::open_path_with_legacy_identity(&db_path, &ws_id, actor_id).unwrap();

    let main_rec = record("main-1", "native-old", "Brain", 0, ManualSessionRole::Main);
    db.register_fresh_manual_session(&main_rec, 5050, &scope)
        .unwrap();
    let reservation = MainReservation::new(main_rec.clone(), scope.clone(), 5050, 1);

    // 1. Stage provisional replacement; prior reserved Main stays intact and locked.
    let replacement = AgentSession::new("native-new-1").unwrap();
    let receipt = db
        .stage_provisional_replacement(&reservation, &replacement, 2)
        .unwrap()
        .expect("stage provisional");
    assert!(
        db.reuse_reserved_main(&reservation).unwrap(),
        "prior reserved Main lock must remain protected during provisional staging"
    );

    // 2. Roll back failed replacement -> removes ONLY provisional row, prior Main still reserved.
    assert!(db.rollback_provisional_receipt(&receipt).unwrap());
    assert!(
        !db.rollback_provisional_receipt(&receipt).unwrap(),
        "repeated rollback is idempotent no-op"
    );
    assert!(db.reuse_reserved_main(&reservation).unwrap());
    assert_eq!(db.manual_sessions(&scope).unwrap(), vec![main_rec]);

    // 3. Stage a second replacement and commit -> mapping swaps and old native unlocks.
    let replacement2 = AgentSession::new("native-new-2").unwrap();
    let receipt2 = db
        .stage_provisional_replacement(&reservation, &replacement2, 3)
        .unwrap()
        .expect("stage second provisional");
    assert!(db.commit_provisional_replacement(&receipt2).unwrap());
    let rows = db.manual_sessions(&scope).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].agent_session, replacement2);
    // Prior reservation is no longer valid after commit, and rolling back after commit is a no-op.
    assert!(!db.reuse_reserved_main(&reservation).unwrap());
    assert!(!db.rollback_provisional_receipt(&receipt2).unwrap());
}
