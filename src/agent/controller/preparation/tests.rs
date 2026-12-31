use std::sync::Arc;

use super::Preparation;
use crate::{
    access::AccessPolicy,
    actor::test_actor,
    agent::{
        AgentError, AgentFrontend, AgentKind, AgentSession, AgentTransport, CompletionStrategy,
        HookMetadata, InputSequence, LaunchRequest, LaunchSpec, SessionPlan,
    },
    workspace::{WorkspaceContext, WorkspaceId, WorkspaceName},
};

struct StubFrontend;

impl AgentFrontend for StubFrontend {
    fn kind(&self) -> AgentKind {
        AgentKind::Codex
    }

    fn configured_command(&self) -> Option<&str> {
        None
    }

    fn ensure_available(&self) -> Result<(), AgentError> {
        Ok(())
    }

    fn launch_spec(&self, request: &LaunchRequest) -> Result<LaunchSpec, AgentError> {
        Ok(LaunchSpec::new(
            "codex".to_owned(),
            request.workspace().root().to_path_buf(),
            Vec::new(),
            HookMetadata::none(),
        ))
    }

    fn rollback_launch(&self, _request: &LaunchRequest) -> Result<(), AgentError> {
        Ok(())
    }

    fn input_for(
        &self,
        _action: crate::agent::AgentAction<'_>,
    ) -> Result<InputSequence, AgentError> {
        Ok(InputSequence::bytes(b""))
    }

    fn completion_strategy(&self) -> Result<CompletionStrategy, AgentError> {
        Ok(CompletionStrategy::Hook)
    }

    fn resume_candidate_exists(&self, _session: &AgentSession) -> Result<bool, AgentError> {
        Ok(false)
    }

    fn response_id(&self, session: &AgentSession) -> Result<String, AgentError> {
        Ok(session.as_str().to_owned())
    }

    fn can_resume_response_session(&self, _session: &AgentSession) -> Result<bool, AgentError> {
        Ok(false)
    }
}

struct NoopTransport {
    spawned: usize,
}

impl AgentTransport for NoopTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        self.spawned += 1;
        Ok(())
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        true
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        Ok(())
    }
}

fn make_ws(home: &std::path::Path, root: &std::path::Path) -> Arc<WorkspaceContext> {
    std::fs::create_dir_all(root).unwrap();
    let id = WorkspaceId::new();
    crate::workspace::WorkspaceManifest::new(id)
        .write_new(root)
        .unwrap();
    Arc::new(
        WorkspaceContext::new(
            home,
            id,
            WorkspaceName::parse("alpha").unwrap(),
            root,
            "pablo",
            home,
        )
        .unwrap(),
    )
}

#[test]
fn overlapping_launch_a_drop_preserves_launch_b_capabilities_and_bundle() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let root = temp.path().join("ws");
    let ws = make_ws(&home, &root);
    let actor = test_actor("pablo");

    // Launch A begins preparation before capabilities_dir exists.
    let req_a = LaunchRequest::new(
        Arc::clone(&ws),
        actor.clone(),
        SessionPlan::Fresh(AgentSession::new("a").unwrap()),
        None,
        AccessPolicy::default(),
    );
    let prepared_a =
        Preparation::begin(&ws, &actor, &StubFrontend, &req_a, None).expect("prepare A");
    let bundle_a = prepared_a
        .bundle
        .as_ref()
        .expect("bundle A")
        .root()
        .to_path_buf();

    // Launch B starts concurrently, creates capabilities_dir and its own artifacts + bundle.
    let cap_dir = ws.paths().capabilities_dir();
    std::fs::create_dir_all(&cap_dir).unwrap();
    let b_cap_file = cap_dir.join("launch-b-mcp.json");
    std::fs::write(&b_cap_file, b"{\"mcpServers\":{}}").unwrap();
    let req_b = LaunchRequest::new(
        Arc::clone(&ws),
        actor.clone(),
        SessionPlan::Fresh(AgentSession::new("b").unwrap()),
        None,
        AccessPolicy::default(),
    );
    let prepared_b =
        Preparation::begin(&ws, &actor, &StubFrontend, &req_b, None).expect("prepare B");
    let bundle_b = prepared_b
        .bundle
        .as_ref()
        .expect("bundle B")
        .root()
        .to_path_buf();

    // Launch A fails / is dropped before spawn.
    drop(prepared_a);

    assert!(
        !bundle_a.exists(),
        "dropped launch A bundle must be cleaned up"
    );
    assert!(
        b_cap_file.exists(),
        "launch B capability file must survive overlapping launch A drop"
    );
    assert!(
        bundle_b.exists(),
        "launch B bundle must survive launch A drop"
    );
    drop(prepared_b);
}

#[test]
fn fifo_lifecycle_script_fails_closed_without_blocking_and_pre_spawn_recheck_catches_tamper() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let root = temp.path().join("ws");
    let ws = make_ws(&home, &root);
    let actor = test_actor("pablo");
    let hooks_dir = root.join(".brain/hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap();

    // 1. FIFO at managed hook path must fail closed immediately (O_NONBLOCK), never hang.
    let fifo_path = hooks_dir.join("agent_session_start_hook.py");
    nix::unistd::mkfifo(&fifo_path, nix::sys::stat::Mode::S_IRWXU).expect("create fifo");
    let req = LaunchRequest::new(
        Arc::clone(&ws),
        actor.clone(),
        SessionPlan::Fresh(AgentSession::new("fifo").unwrap()),
        None,
        AccessPolicy::default(),
    );
    let err = Preparation::begin(&ws, &actor, &StubFrontend, &req, None)
        .err()
        .expect("FIFO managed hook must fail closed");
    assert!(
        err.to_string().contains("verification failed"),
        "unexpected FIFO error: {err}"
    );
    std::fs::remove_file(&fifo_path).unwrap();

    // 2. Valid script mutated between begin() and spawn() must fail at pre-spawn recheck.
    std::fs::write(
        &fifo_path,
        include_bytes!("../../../../scripts/agent_session_start_hook.py"),
    )
    .unwrap();
    let prepared = Preparation::begin(&ws, &actor, &StubFrontend, &req, None).expect("begin valid");
    std::fs::write(&fifo_path, b"#!/usr/bin/env python3\nprint('tampered')\n").unwrap();
    let mut transport = NoopTransport { spawned: 0 };
    let mut active_bundle = None;
    let spawn_err = Preparation::spawn(
        prepared,
        &StubFrontend,
        &mut transport,
        &mut active_bundle,
        &mut None,
        &mut crate::agent::controller::stop::StopState::Running,
    )
    .expect_err("mutated script must fail pre-spawn recheck");
    assert!(
        spawn_err.to_string().contains("changed before spawn"),
        "unexpected recheck error: {spawn_err}"
    );
    assert_eq!(
        transport.spawned, 0,
        "transport.spawn must not run on recheck failure"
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
        Preparation::begin(&ws_a, &actor, &frontend, &req, None),
        Err(AgentError::ContextMismatch)
    ));
}
