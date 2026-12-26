//! What of the user's own Claude folder a launched session can see.

use super::*;
use brain::{
    access::{MachineCapabilityEnvironment, capability_plan},
    config::Config,
};

fn write(path: &Path, contents: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

/// The names in the private Claude folder of a launch in this mode, for a user
/// with rules, one skill and one plugin.
fn shared_with(mode: AccessMode) -> Vec<String> {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let native = home.join(".claude");
    write(
        &home.join(".claude.json"),
        r#"{"hasCompletedOnboarding": true, "projects": {}}"#,
    );
    write(&native.join("CLAUDE.md"), "personal rules");
    write(&native.join("rules/style.md"), "short words");
    write(&native.join("skills/handoff/SKILL.md"), "hand off");
    write(&native.join("plugins/installed_plugins.json"), "{}");
    write(&native.join("plugins/known_marketplaces.json"), "{}");

    let ws = make_workspace(&tmp.path().join("workspace"), &home);
    let actor = test_actor();
    let fake_claude =
        compiled_fixture::repo_fake_bin("claude/claude", "fake-claude-m1-wiring-setup");
    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Claude,
        fake_claude.display().to_string(),
        actor.clone(),
        Box::new(transport.clone()),
    );
    let mut request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("claude-setup-1").unwrap()),
        None,
        mode,
    );
    if mode == AccessMode::WorkspaceOnly {
        let machine =
            MachineCapabilityEnvironment::from_value(ws.id(), serde_json::json!({})).unwrap();
        let config = Config {
            access_mode: mode,
            ..Config::default()
        };
        request = request.with_capability_plan(capability_plan(&config, &machine).unwrap());
    }
    controller.launch(&request).expect("claude launch succeeds");

    let spec = transport.0.lock().unwrap()[0].clone();
    let private = PathBuf::from(env_value(&spec, "CLAUDE_CONFIG_DIR").unwrap());
    ["CLAUDE.md", "rules/style.md", "skills/handoff", "plugins"]
        .into_iter()
        .filter(|name| private.join(name).exists())
        .map(str::to_owned)
        .collect()
}

#[test]
fn an_unrestricted_session_sees_the_users_rules_skills_and_plugins() {
    assert_eq!(
        shared_with(AccessMode::Unrestricted),
        ["CLAUDE.md", "rules/style.md", "skills/handoff", "plugins"]
    );
}

/// `allowed_skills` names the skills of a workspace-only session.
#[test]
fn a_workspace_only_session_sees_the_users_rules_alone() {
    assert_eq!(
        shared_with(AccessMode::WorkspaceOnly),
        ["CLAUDE.md", "rules/style.md"]
    );
}
