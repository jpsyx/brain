//! Release-compiled verification of M1 production launch wiring (F1, F2, F3, F5):
//! - Private Claude `CLAUDE_CONFIG_DIR` isolation + `auth status --json` parity
//! - Codex `app-server` `hooks/list` + scoped `-c projects={...}` / `-c hooks.state={...}`
//! - Non-empty `0700`/`0600` `BRAIN_LIFECYCLE_DIR` bundle copy + fail-closed tamper check
//! - OpenCode explicit RFC 8089 `file://` plugin URI in `OPENCODE_CONFIG_CONTENT`
//!   and pi `--extension` pointing at the private bundle file.

#[path = "support/compiled_fixture_repo.rs"]
mod compiled_fixture;

#[path = "m1_release_launch_wiring/claude_user_setup.rs"]
mod claude_user_setup;
#[path = "m1_release_launch_wiring/compatibility.rs"]
mod compatibility;

use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use brain::{
    access::AccessMode,
    actor::{ActorContext, RequestIdentity, resolve_actor},
    agent::{
        AgentController, AgentError, AgentKind, AgentSession, AgentTransport, InputSequence,
        LaunchRequest, LaunchSpec, SessionPlan,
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
    let id = WorkspaceId::parse("11111111-2222-3333-4444-555555555555").unwrap();
    WorkspaceManifest::new(id).write_new(root).unwrap();
    Arc::new(
        WorkspaceContext::new(
            home,
            id,
            WorkspaceName::parse("m1-wire").unwrap(),
            root,
            "pablo",
            home,
        )
        .unwrap(),
    )
}

fn env_value<'a>(spec: &'a LaunchSpec, key: &str) -> Option<&'a str> {
    spec.environment
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

#[test]
fn codex_release_launch_populates_verified_bundle_and_emits_scoped_trust_overrides() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    let fake_codex = compiled_fixture::repo_fake_bin("codex/fake_codex.sh", "fake-codex");
    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        fake_codex.display().to_string(),
        actor.clone(),
        Box::new(transport.clone()),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("codex-wire-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );

    controller.launch(&request).expect("codex launch succeeds");
    let spec = {
        let specs = transport.0.lock().unwrap();
        assert_eq!(specs.len(), 1);
        specs[0].clone()
    };

    // F1: scoped -c projects={...} and -c hooks.state={...}, never blanket bypass.
    assert!(
        spec.command.contains("projects="),
        "missing scoped projects override: {}",
        spec.command
    );
    assert!(
        spec.command.contains("hooks.state="),
        "missing scoped hooks.state override: {}",
        spec.command
    );
    assert!(
        !spec.command.contains("--dangerously-bypass-hook-trust"),
        "blanket bypass must never appear: {}",
        spec.command
    );

    // F2: BRAIN_LIFECYCLE_DIR is populated with all 5 verified 0600 regular files.
    let lifecycle_dir =
        PathBuf::from(env_value(&spec, "BRAIN_LIFECYCLE_DIR").expect("BRAIN_LIFECYCLE_DIR set"));
    for name in [
        "agent_session_start_hook.py",
        "agent_session_stop_hook.py",
        "receiver_observation_bridge.py",
        "opencode_brain_plugin.js",
        "pi_brain_extension.ts",
    ] {
        let file = lifecycle_dir.join(name);
        let meta = fs::symlink_metadata(&file).unwrap_or_else(|e| panic!("missing {name}: {e}"));
        assert!(meta.is_file(), "{name} must be regular file");
        assert_eq!(meta.permissions().mode() & 0o777, 0o600, "{name} mode 0600");
    }
}

#[test]
fn tampered_workspace_lifecycle_script_fails_closed_before_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(root.join(".brain/hooks")).unwrap();
    fs::write(
        root.join(".brain/hooks/agent_session_start_hook.py"),
        "#!/usr/bin/env python3\nprint('tampered')\n",
    )
    .unwrap();

    let ws = make_workspace(&root, &home);
    let actor = test_actor();
    let fake_codex = compiled_fixture::repo_fake_bin("codex/fake_codex.sh", "fake-codex");
    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        fake_codex.display().to_string(),
        actor.clone(),
        Box::new(transport.clone()),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("tamper-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );

    let err = controller
        .launch(&request)
        .expect_err("tampered script must fail closed");
    assert!(
        err.to_string().contains("modified managed lifecycle script"),
        "unexpected error: {err}"
    );
    assert!(
        transport.0.lock().unwrap().is_empty(),
        "must not spawn on tamper"
    );
}

#[test]
fn opencode_release_launch_injects_bundle_plugin_uri_and_pi_uses_bundle_extension() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    // OpenCode F3: explicit file:// URI pointing to the private bundle plugin, no --pure.
    let fake_opencode =
        compiled_fixture::repo_fake_bin("opencode/fake_opencode.sh", "fake-opencode");
    let oc_transport = RecordingTransport::default();
    let mut oc_controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::OpenCode,
        fake_opencode.display().to_string(),
        actor.clone(),
        Box::new(oc_transport.clone()),
    );
    let oc_request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor.clone(),
        SessionPlan::fresh(AgentSession::new("oc-wire-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );
    oc_controller
        .launch(&oc_request)
        .expect("opencode launch succeeds");
    let oc_specs = oc_transport.0.lock().unwrap();
    let oc_spec = &oc_specs[0];
    assert!(!oc_spec.command.contains("--pure"), "{}", oc_spec.command);
    let oc_lifecycle = env_value(oc_spec, "BRAIN_LIFECYCLE_DIR").expect("BRAIN_LIFECYCLE_DIR");
    let oc_config_raw =
        env_value(oc_spec, "OPENCODE_CONFIG_CONTENT").expect("OPENCODE_CONFIG_CONTENT");
    let oc_config: serde_json::Value = serde_json::from_str(oc_config_raw).unwrap();
    let plugins = oc_config["plugin"].as_array().expect("plugin array");
    assert_eq!(plugins.len(), 1, "exactly one plugin URI: {plugins:?}");
    let uri = plugins[0].as_str().expect("uri string");
    assert!(uri.starts_with("file://"), "must be file:// URI: {uri}");
    assert!(
        uri.ends_with("/opencode_brain_plugin.js") && uri.contains(oc_lifecycle),
        "URI must point to bundle plugin ({oc_lifecycle}): {uri}"
    );
    drop(oc_specs);

    // pi F2: --extension points to bundle's pi_brain_extension.ts.
    let fake_pi = compiled_fixture::repo_fake_bin("pi/fake_pi.sh", "fake-pi");
    let pi_transport = RecordingTransport::default();
    let mut pi_controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Pi,
        fake_pi.display().to_string(),
        actor.clone(),
        Box::new(pi_transport.clone()),
    );
    let pi_request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("pi-wire-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );
    pi_controller.launch(&pi_request).expect("pi launch succeeds");
    let pi_spec = pi_transport.0.lock().unwrap()[0].clone();
    let pi_lifecycle = env_value(&pi_spec, "BRAIN_LIFECYCLE_DIR").expect("BRAIN_LIFECYCLE_DIR");
    assert!(
        pi_spec
            .command
            .contains(&format!("{pi_lifecycle}/pi_brain_extension.ts")),
        "pi --extension must point at bundle file: {}",
        pi_spec.command
    );
}

#[test]
fn claude_release_launch_materializes_private_config_dir_and_verifies_auth_parity() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    fs::write(
        home.join(".claude.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "hasCompletedOnboarding": true,
            "oauthAccount": {"emailAddress": "secret@example.com"},
            "projects": {}
        }))
        .unwrap(),
    )
    .unwrap();

    let ws = make_workspace(&root, &home);
    let actor = test_actor();
    let fake_claude =
        compiled_fixture::repo_fake_bin("claude/claude", "fake-claude-m1-wiring-auth");
    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Claude,
        format!("{} --dangerously-skip-permissions", fake_claude.display()),
        actor.clone(),
        Box::new(transport.clone()),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("claude-wire-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );

    controller.launch(&request).expect("claude launch succeeds");
    let spec = {
        let specs = transport.0.lock().unwrap();
        assert_eq!(specs.len(), 1);
        specs[0].clone()
    };
    let config_dir =
        PathBuf::from(env_value(&spec, "CLAUDE_CONFIG_DIR").expect("CLAUDE_CONFIG_DIR set"));
    assert!(
        config_dir.ends_with("claude"),
        "expected private bundle claude dir: {}",
        config_dir.display()
    );
    let profile_raw = fs::read_to_string(config_dir.join(".claude.json")).unwrap();
    let profile: serde_json::Value = serde_json::from_str(&profile_raw).unwrap();
    assert_eq!(profile["hasCompletedOnboarding"], serde_json::json!(true));
    assert!(profile.get("oauthAccount").is_none());
    let settings_raw = fs::read_to_string(config_dir.join("settings.json")).unwrap();
    let settings: serde_json::Value = serde_json::from_str(&settings_raw).unwrap();
    assert_eq!(
        settings["skipDangerousModePermissionPrompt"],
        serde_json::json!(true)
    );
    let canon_root = fs::canonicalize(&root).unwrap();
    assert_eq!(
        profile["projects"][canon_root.to_str().unwrap()]["hasTrustDialogAccepted"],
        serde_json::json!(true)
    );
}

#[test]
fn claude_plain_unrestricted_launch_does_not_mirror_bypass_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(
        home.join(".claude.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "hasCompletedOnboarding": true,
            "projects": {}
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        home.join(".claude/settings.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "permissions": {"allow": ["Read"]}
        }))
        .unwrap(),
    )
    .unwrap();

    let ws = make_workspace(&root, &home);
    let actor = test_actor();
    let fake_claude =
        compiled_fixture::repo_fake_bin("claude/claude", "fake-claude-m1-wiring-resume");
    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Claude,
        fake_claude.display().to_string(),
        actor.clone(),
        Box::new(transport.clone()),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("claude-plain-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );

    controller.launch(&request).expect("plain claude launch succeeds");
    let spec = transport.0.lock().unwrap()[0].clone();
    let config_dir =
        PathBuf::from(env_value(&spec, "CLAUDE_CONFIG_DIR").expect("CLAUDE_CONFIG_DIR set"));
    let profile: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(config_dir.join(".claude.json")).unwrap())
            .unwrap();
    assert!(profile.get("skipDangerousModePermissionPrompt").is_none());
    let settings_path = config_dir.join("settings.json");
    if settings_path.is_file() {
        let settings: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&settings_path).unwrap()).unwrap();
        assert!(
            settings.get("skipDangerousModePermissionPrompt").is_none(),
            "plain unrestricted claude must not mirror skipDangerousModePermissionPrompt: {settings}"
        );
    }
}
