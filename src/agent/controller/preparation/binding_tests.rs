use std::{
    fs,
    os::unix::fs::{PermissionsExt as _, symlink},
    path::Path,
    sync::{Arc, Mutex},
};

use crate::{
    access::AccessMode,
    actor::{ActorContext, RequestIdentity, resolve_actor},
    agent::{
        AgentController, AgentError, AgentKind, AgentSession, AgentTransport, InputSequence,
        LaunchRequest, LaunchSpec, SessionPlan, compiled_fixture,
    },
    users::{USERS_SCHEMA_VERSION, User, UserId, Users},
    workspace::{WorkspaceContext, WorkspaceId, WorkspaceManifest, WorkspaceName},
};

#[derive(Default, Clone)]
struct RecordingTransport(Arc<Mutex<Vec<LaunchSpec>>>);

impl AgentTransport for RecordingTransport {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        self.0.lock().unwrap().push(spec.clone());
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

fn test_actor() -> ActorContext {
    let pablo = UserId::parse("pablo").unwrap();
    let users = Users {
        schema_version: USERS_SCHEMA_VERSION,
        users: vec![User {
            id: pablo.clone(),
            name: "Pablo".to_owned(),
            phones: Vec::new(),
            emails: Vec::new(),
            response_email: None,
        }],
    };
    resolve_actor(&pablo, RequestIdentity::Local, &users).unwrap()
}

fn make_workspace(root: &Path, home: &Path) -> Arc<WorkspaceContext> {
    fs::create_dir_all(root).unwrap();
    let id = WorkspaceId::parse("22222222-3333-4444-5555-666666666666").unwrap();
    WorkspaceManifest::new(id).write_new(root).unwrap();
    Arc::new(
        WorkspaceContext::new(
            home,
            id,
            WorkspaceName::parse("bind-test").unwrap(),
            root,
            "pablo",
            home,
        )
        .unwrap(),
    )
}

fn write_fake_codex_0179(dir: &Path, name: &str) -> std::path::PathBuf {
    let script = dir.join(format!("{name}.sh"));
    let body = "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo \"codex-cli 0.179.0\"\n  exit 0\nfi\nexit 0\n";
    fs::write(&script, body).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    compiled_fixture::wrap_script(dir, name, &script, &[])
}

#[test]
fn prepared_launch_rejects_symlink_target_swap_before_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    let good = compiled_fixture::fake_codex_bin();
    let bad = write_fake_codex_0179(tmp.path(), "codex-bad");
    let link = tmp.path().join("codex-active");
    symlink(good, &link).unwrap();

    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        link.display().to_string(),
        actor.clone(),
        Box::new(transport.clone()),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("codex-bind-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );

    let prepared = controller
        .prepare_launch(&request)
        .expect("prepare succeeds against supported 0.178.0");

    // Swap symlink atomically to unsupported 0.179.0 before spawn barrier.
    let tmp_link = tmp.path().join("codex-active.tmp");
    symlink(&bad, &tmp_link).unwrap();
    fs::rename(&tmp_link, &link).unwrap();

    let err = controller
        .spawn_prepared(prepared)
        .expect_err("spawn_prepared must reject executable swapped after prepare");
    assert!(
        err.to_string().contains("changed before spawn"),
        "expected executable-change error, got: {err}"
    );
    assert!(
        transport.0.lock().unwrap().is_empty(),
        "swapped executable must never reach transport.spawn()"
    );
}

#[test]
fn prepared_launch_rejects_same_size_binary_replacement_before_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    let good = compiled_fixture::fake_codex_bin();
    let target = tmp.path().join("codex");
    fs::copy(good, &target).unwrap();
    let good_cfg = format!("{}.cfg", good.display());
    fs::copy(&good_cfg, format!("{}.cfg", target.display())).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();

    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        target.display().to_string(),
        actor.clone(),
        Box::new(transport.clone()),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("codex-bind-2").unwrap()),
        None,
        AccessMode::Unrestricted,
    );

    let prepared = controller
        .prepare_launch(&request)
        .expect("prepare succeeds against copied codex binary");

    // Mutate the binary in place keeping the exact same byte length so SHA-256 changes.
    let mut bytes = fs::read(&target).unwrap();
    let orig_len = bytes.len();
    let last = bytes.last_mut().unwrap();
    *last = last.wrapping_add(1);
    assert_eq!(bytes.len(), orig_len);
    fs::write(&target, &bytes).unwrap();

    let err = controller
        .spawn_prepared(prepared)
        .expect_err("spawn_prepared must reject modified binary bytes");
    assert!(
        err.to_string().contains("changed before spawn"),
        "expected executable-change error, got: {err}"
    );
    assert!(
        transport.0.lock().unwrap().is_empty(),
        "modified binary must never reach transport.spawn()"
    );
}
