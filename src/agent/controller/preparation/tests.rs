use std::sync::Arc;

use super::{Preparation, rollback_scoped_capabilities, snapshot_capability_entries};
use crate::{
    access::AccessPolicy,
    actor::test_actor,
    agent::{AgentError, AgentSession, LaunchRequest, SessionPlan},
    workspace::{WorkspaceContext, WorkspaceId, WorkspaceName},
};

#[test]
fn scoped_capability_rollback_preserves_preexisting_live_launch_artifacts() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let root = temp.path().join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let ws = WorkspaceContext::new(
        &home,
        WorkspaceId::new(),
        WorkspaceName::parse("alpha").unwrap(),
        &root,
        "pablo",
        &home,
    )
    .unwrap();

    // First live launch already materialized its MCP config.
    let cap_dir = ws.paths().capabilities_dir();
    std::fs::create_dir_all(&cap_dir).unwrap();
    let first_live = cap_dir.join("live-launch-1.json");
    std::fs::write(&first_live, b"{\"mcpServers\":{}}").unwrap();

    // Second launch snapshots preexisting entries, writes its own artifact, then rolls back.
    let snap = snapshot_capability_entries(&ws);
    let second_new = cap_dir.join("failed-launch-2.json");
    std::fs::write(&second_new, b"{\"mcpServers\":{}}").unwrap();
    rollback_scoped_capabilities(&ws, snap.as_ref());

    assert!(
        first_live.exists(),
        "pre-existing live launch capability artifact must survive second launch rollback"
    );
    assert!(
        !second_new.exists(),
        "newly created artifact from failed second launch must be removed"
    );
}

#[test]
fn preparation_rejects_mismatched_root_with_same_uuid_before_probing() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let root_a = temp.path().join("a");
    let root_b = temp.path().join("b");
    std::fs::create_dir_all(&root_a).unwrap();
    std::fs::create_dir_all(&root_b).unwrap();
    let shared_id = WorkspaceId::new();
    let ws_a = Arc::new(
        WorkspaceContext::new(
            &home,
            shared_id,
            WorkspaceName::parse("a").unwrap(),
            &root_a,
            "pablo",
            &home,
        )
        .unwrap(),
    );
    let ws_b = Arc::new(
        WorkspaceContext::new(
            &home,
            shared_id,
            WorkspaceName::parse("a").unwrap(),
            &root_b,
            "pablo",
            &home,
        )
        .unwrap(),
    );
    let actor = test_actor("pablo");
    let req = LaunchRequest::new(
        ws_b,
        actor.clone(),
        SessionPlan::Fresh(AgentSession::new("s1").unwrap()),
        None,
        AccessPolicy::default(),
    );
    let frontend = crate::agent::ClaudeFrontend::new(
        "claude".to_owned(),
        root_a,
        home.join(".claude/projects"),
    );
    assert!(matches!(
        Preparation::begin(&ws_a, &actor, &frontend, &req),
        Err(AgentError::ContextMismatch)
    ));
}
