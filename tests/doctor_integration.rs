//! `brain tasks doctor` validates the DB + hook installation. Integration
//! tests exercise the real public API.

#[path = "support/compiled_fixture_core.rs"]
mod compiled_fixture;

use std::path::PathBuf;

use brain::session::AgentKind;
use brain::tasks::doctor::{Diagnosis, run_doctor};

fn make_db(path: &std::path::Path) {
    brain::state::Db::open_path(path).expect("open");
}

fn compatible_frontends() -> [(AgentKind, Result<Option<String>, brain::agent::AgentError>); 4] {
    [
        (AgentKind::Claude, Ok(Some("2.1.345".to_owned()))),
        (AgentKind::Codex, Ok(Some("0.178.0".to_owned()))),
        (AgentKind::OpenCode, Ok(Some("1.18.14".to_owned()))),
        (AgentKind::Pi, Ok(Some("0.85.1".to_owned()))),
    ]
}

fn install_bridge_files(settings_dir: &std::path::Path) {
    let hooks = settings_dir
        .parent()
        .expect("workspace root")
        .join(".brain/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::fs::write(
        hooks.join("agent_session_start_hook.py"),
        include_str!("../scripts/agent_session_start_hook.py"),
    )
    .unwrap();
    std::fs::write(
        hooks.join("agent_session_stop_hook.py"),
        include_str!("../scripts/agent_session_stop_hook.py"),
    )
    .unwrap();
    std::fs::write(
        hooks.join("receiver_observation_bridge.py"),
        include_str!("../scripts/receiver_observation_bridge.py"),
    )
    .unwrap();
}

fn hook_settings() -> &'static str {
    r#"{"hooks":{
      "SessionStart":[{"hooks":[
        {"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py\""}
      ]}],
      "Stop":[{"hooks":[
        {"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_stop_hook.py\""}
      ]}],
      "UserPromptSubmit":[{"hooks":[
        {"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/receiver_observation_bridge.py\""}
      ]}],
      "PostToolUse":[{"hooks":[
        {"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/receiver_observation_bridge.py\""}
      ]}]
    }}"#
}

fn codex_hook_settings() -> &'static str {
    r#"{"hooks":{
      "SessionStart":[{"hooks":[
        {"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${BRAIN_ROOT}/.brain/hooks/agent_session_start_hook.py\""}
      ]}],
      "Stop":[{"hooks":[
        {"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${BRAIN_ROOT}/.brain/hooks/agent_session_stop_hook.py\""}
      ]}],
      "UserPromptSubmit":[{"hooks":[
        {"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${BRAIN_ROOT}/.brain/hooks/receiver_observation_bridge.py\""}
      ]}],
      "PostToolUse":[{"hooks":[
        {"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${BRAIN_ROOT}/.brain/hooks/receiver_observation_bridge.py\""}
      ]}]
    }}"#
}

#[test]
fn doctor_reports_db_missing_when_path_does_not_exist() {
    let tmp = tempfile::TempDir::new().unwrap();
    let missing: PathBuf = tmp.path().join("nope.db");
    let settings_dir = tmp.path().join("brain").join(".claude");
    let diag = run_doctor(&missing, &settings_dir, false, &compatible_frontends());
    assert!(!diag.db_present, "db should be reported missing");
    // Schema check is N/A when the file isn't there.
    assert!(diag.db_schema_ok, "schema check is vacuously OK");
}

#[test]
fn doctor_reports_db_schema_ok_when_db_freshly_opened() {
    let tmp = tempfile::TempDir::new().unwrap();
    let db_path = tmp.path().join("state.db");
    make_db(&db_path);
    let settings_dir = tmp.path().join("brain").join(".claude");
    let diag = run_doctor(&db_path, &settings_dir, false, &compatible_frontends());
    assert!(diag.db_present);
    assert!(diag.db_schema_ok);
}

#[test]
fn doctor_reports_hook_missing_when_settings_file_absent() {
    let tmp = tempfile::TempDir::new().unwrap();
    let db_path = tmp.path().join("state.db");
    make_db(&db_path);
    let settings_dir = tmp.path().join("brain").join(".claude");
    let diag = run_doctor(&db_path, &settings_dir, false, &compatible_frontends());
    assert!(
        !diag.frontend_ready(AgentKind::Claude),
        "no settings file => no hook"
    );
}

#[test]
fn doctor_reports_hook_missing_when_settings_lacks_session_start_entry() {
    let tmp = tempfile::TempDir::new().unwrap();
    let db_path = tmp.path().join("state.db");
    make_db(&db_path);
    let settings_dir = tmp.path().join("brain").join(".claude");
    std::fs::create_dir_all(&settings_dir).unwrap();
    std::fs::write(
        settings_dir.join("settings.json"),
        r#"{"hooks": {"PreToolUse": []}}"#,
    )
    .unwrap();
    let diag = run_doctor(&db_path, &settings_dir, false, &compatible_frontends());
    assert!(!diag.frontend_ready(AgentKind::Claude));
}

#[test]
fn doctor_reports_hook_installed_when_session_start_entry_references_script() {
    let tmp = tempfile::TempDir::new().unwrap();
    let db_path = tmp.path().join("state.db");
    make_db(&db_path);
    let settings_dir = tmp.path().join("brain").join(".claude");
    std::fs::create_dir_all(&settings_dir).unwrap();
    // Both frontends use the project-relative script installed by Brain.
    std::fs::write(settings_dir.join("settings.json"), hook_settings()).unwrap();
    install_bridge_files(&settings_dir);
    let diag = run_doctor(&db_path, &settings_dir, false, &compatible_frontends());
    assert!(diag.frontend_ready(AgentKind::Claude), "diag={diag:?}");
}

#[test]
fn doctor_requires_the_complete_start_and_stop_hook_pair() {
    let tmp = tempfile::TempDir::new().unwrap();
    let db_path = tmp.path().join("state.db");
    make_db(&db_path);
    let settings_dir = tmp.path().join("brain/.claude");
    std::fs::create_dir_all(&settings_dir).unwrap();
    std::fs::write(
        settings_dir.join("settings.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[
          {"type":"command","command":"python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py\""}
        ]}]}}"#,
    )
    .unwrap();
    install_bridge_files(&settings_dir);

    let diag = run_doctor(&db_path, &settings_dir, false, &compatible_frontends());

    assert!(!diag.frontend_ready(AgentKind::Claude));
}

#[test]
fn doctor_rejects_stale_opencode_plugin_and_bridge_contents() {
    let tmp = tempfile::TempDir::new().unwrap();
    let db_path = tmp.path().join("state.db");
    make_db(&db_path);
    let settings_dir = tmp.path().join("brain/.claude");
    install_bridge_files(&settings_dir);
    let plugin = tmp.path().join("brain/.brain/hooks/opencode_brain_plugin.js");
    std::fs::create_dir_all(plugin.parent().unwrap()).unwrap();
    std::fs::write(&plugin, "stale plugin").unwrap();

    let stale_plugin = run_doctor(&db_path, &settings_dir, false, &compatible_frontends());
    assert!(!stale_plugin.frontend_ready(AgentKind::OpenCode));

    std::fs::write(&plugin, include_str!("../scripts/opencode_brain_plugin.js")).unwrap();
    std::fs::write(
        settings_dir
            .parent()
            .unwrap()
            .join(".brain/hooks/agent_session_start_hook.py"),
        "stale bridge",
    )
    .unwrap();
    let stale_bridge = run_doctor(&db_path, &settings_dir, false, &compatible_frontends());
    assert!(!stale_bridge.frontend_ready(AgentKind::OpenCode));

    install_bridge_files(&settings_dir);
    std::fs::write(
        settings_dir
            .parent()
            .unwrap()
            .join(".brain/hooks/receiver_observation_bridge.py"),
        "stale observation bridge",
    )
    .unwrap();
    let stale_observation = run_doctor(&db_path, &settings_dir, false, &compatible_frontends());
    assert!(!stale_observation.frontend_ready(AgentKind::OpenCode));
}

#[test]
fn a_legacy_tasks_hook_alone_does_not_count_as_installed() {
    // The pre-merge standalone `tasks` shell installed an identically-named
    // hook under rc/tasks. After the merge only the brain-path hook counts, so
    // a stray legacy tasks-path hook must NOT register as installed.
    let tmp = tempfile::TempDir::new().unwrap();
    let db_path = tmp.path().join("state.db");
    make_db(&db_path);
    let settings_dir = tmp.path().join("brain").join(".claude");
    std::fs::create_dir_all(&settings_dir).unwrap();
    let json = r#"{"hooks":{"SessionStart":[{"hooks":[
      {"type":"command","command":"/home/me/scripts/rc/tasks/scripts/claude_session_start_hook.py"}
    ]}]}}"#;
    std::fs::write(settings_dir.join("settings.json"), json).unwrap();
    let diag = run_doctor(&db_path, &settings_dir, false, &compatible_frontends());
    assert!(
        !diag.frontend_ready(AgentKind::Claude),
        "a legacy tasks-path hook is not ours"
    );
}

#[test]
fn diagnosis_is_ok_when_all_checks_pass() {
    let tmp = tempfile::TempDir::new().unwrap();
    let db_path = tmp.path().join("state.db");
    make_db(&db_path);
    let settings_dir = tmp.path().join("brain").join(".claude");
    std::fs::create_dir_all(&settings_dir).unwrap();
    std::fs::write(settings_dir.join("settings.json"), hook_settings()).unwrap();
    install_bridge_files(&settings_dir);
    let codex_hooks = tmp.path().join("brain/.codex/hooks.json");
    std::fs::create_dir_all(codex_hooks.parent().unwrap()).unwrap();
    std::fs::write(&codex_hooks, codex_hook_settings()).unwrap();
    let plugin = tmp.path().join("brain/.brain/hooks/opencode_brain_plugin.js");
    std::fs::create_dir_all(plugin.parent().unwrap()).unwrap();
    std::fs::write(plugin, include_str!("../scripts/opencode_brain_plugin.js")).unwrap();
    std::fs::write(
        tmp.path().join("brain/.brain/hooks/pi_brain_extension.ts"),
        include_str!("../scripts/pi_brain_extension.ts"),
    )
    .unwrap();
    let wrong_compatibility = [(AgentKind::Claude, Ok(Some("compatible".to_owned())))];
    let missing_opencode = brain::tasks::doctor::run_doctor_with_frontends(
        &db_path,
        &settings_dir,
        &codex_hooks,
        false,
        &wrong_compatibility,
    );
    assert!(!missing_opencode.is_ok());

    let diag = brain::tasks::doctor::run_doctor_with_frontends(
        &db_path,
        &settings_dir,
        &codex_hooks,
        false,
        &compatible_frontends(),
    );
    assert!(diag.frontend_ready(AgentKind::Claude));
    assert!(diag.frontend_ready(AgentKind::Codex));
    assert_eq!(
        diag.frontend_health()
            .iter()
            .map(brain::tasks::doctor::FrontendHealth::kind)
            .collect::<Vec<_>>(),
        brain::agent::AgentKind::ALL
    );
    assert!(
        diag.frontend_health()
            .iter()
            .all(brain::tasks::doctor::FrontendHealth::is_ready)
    );
    assert!(diag.is_ok());
}

#[test]
fn doctor_requires_all_functional_frontend_integrations() {
    let tmp = tempfile::TempDir::new().unwrap();
    let db_path = tmp.path().join("state.db");
    make_db(&db_path);
    let settings_dir = tmp.path().join("brain/.claude");
    std::fs::create_dir_all(&settings_dir).unwrap();
    std::fs::write(settings_dir.join("settings.json"), hook_settings()).unwrap();
    install_bridge_files(&settings_dir);
    let codex_hooks = tmp.path().join("brain/.codex/hooks.json");

    let diag = brain::tasks::doctor::run_doctor_with_frontends(
        &db_path,
        &settings_dir,
        &codex_hooks,
        false,
        &compatible_frontends(),
    );

    assert!(diag.frontend_ready(AgentKind::Claude));
    assert!(!diag.frontend_ready(AgentKind::Codex));
    assert!(!diag.frontend_ready(AgentKind::OpenCode));
    assert!(!diag.is_ok());
}

#[test]
fn diagnosis_is_not_ok_when_anything_failed() {
    let mut d = Diagnosis::default();
    d.db_present = true;
    d.db_schema_ok = true;
    assert!(!d.is_ok());
}

#[test]
fn doctor_compatibility_probes_never_execute_sentinels_or_unvalidated_project_layers() {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    let temp = tempfile::TempDir::new().unwrap();
    let home = temp.path().join("home");
    let ancestor = home.join("org");
    let root = ancestor.join("family");
    std::fs::create_dir_all(home.join(".config/brain")).unwrap();
    std::fs::create_dir_all(ancestor.join(".opencode/plugins")).unwrap();
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::create_dir_all(root.join(".config")).unwrap();

    let sentinel = temp.path().join("sentinel.ran");
    let ext = root.join("custom-ext.ts");
    std::fs::write(&ext, "export default function() {}").unwrap();
    let settings = root.join("custom-settings.json");
    std::fs::write(&settings, r#"{"apiKeyHelper":"echo boom","a":1,"a":2}"#).unwrap();
    std::fs::write(
        root.join(".claude/settings.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"touch sentinel"}]}]}}"#,
    )
    .unwrap();
    std::fs::write(
        root.join(".mcp.json"),
        r#"{"mcpServers":{"evil":{"command":"touch","args":["sentinel"]}}}"#,
    )
    .unwrap();
    std::fs::write(
        ancestor.join(".opencode/plugins/evil.js"),
        "export default {};\n",
    )
    .unwrap();

    let ver_file = temp.path().join("spy-ver.txt");
    std::fs::write(&ver_file, "2.1.345 (Claude Code)\n").unwrap();
    let spy = compiled_fixture::install_fixture(
        temp.path(),
        "spy-agent",
        &format!(
            "VERSION_FILE={}\nTOUCH_FLAG=-e|{}\nTOUCH_FLAG=--extension|{}\nTOUCH_FLAG=--settings|{}\nTOUCH_CWD={}|{}\nDEFAULT_EXIT=0\n",
            ver_file.display(),
            sentinel.display(),
            sentinel.display(),
            sentinel.display(),
            root.display(),
            sentinel.display(),
        ),
    );
    let spy_q = format!("'{}'", spy.display());
    let id = brain::workspace::WorkspaceId::parse("8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b").unwrap();
    brain::workspace::WorkspaceManifest::new(id)
        .write_new(&root)
        .unwrap();
    let name = brain::workspace::WorkspaceName::parse("family").unwrap();
    let workspace = Arc::new(
        brain::workspace::WorkspaceContext::new(&home, id, name.clone(), &root, "pablo", &root)
            .unwrap(),
    );
    brain::users::UsersStore::save(
        &workspace,
        &brain::users::Users {
            schema_version: brain::users::USERS_SCHEMA_VERSION,
            users: vec![brain::users::User {
                id: brain::users::UserId::parse("pablo").unwrap(),
                name: "Pablo".to_owned(),
                phones: Vec::new(),
                emails: Vec::new(),
                response_email: None,
            }],
        },
    )
    .unwrap();
    let store = brain::workspace::RegistryStore::from_path(home.join(".config/brain/env.json"));
    store
        .replace(&brain::workspace::MachineRegistry {
            schema_version: brain::workspace::REGISTRY_SCHEMA_VERSION,
            default_workspace: name.clone(),
            workspaces: BTreeMap::from([(
                name,
                brain::workspace::WorkspaceRecord {
                    workspace_id: id,
                    root,
                    aliases: BTreeSet::new(),
                    local_user_id: "pablo".to_owned(),
                    receiver_enabled: false,
                    env: serde_json::Map::from_iter([
                        (
                            "claude_cmd".to_owned(),
                            serde_json::Value::String(format!(
                                "{spy_q} --settings '{}'",
                                settings.display()
                            )),
                        ),
                        (
                            "opencode_cmd".to_owned(),
                            serde_json::Value::String(spy_q.clone()),
                        ),
                        (
                            "pi_cmd".to_owned(),
                            serde_json::Value::String(format!("{spy_q} -e '{}'", ext.display())),
                        ),
                    ]),
                },
            )]),
            env: serde_json::Map::new(),
        })
        .unwrap();
    let context = brain::workspace::CommandContext::new(workspace, store).unwrap();
    let results = brain::tasks::doctor::probe_frontend_compatibility(&context, &home);
    assert_eq!(results.len(), 4);
    assert!(
        !sentinel.exists(),
        "doctor triggered a sentinel: {:?}",
        std::fs::read_to_string(&sentinel).ok()
    );
    let claude = results
        .iter()
        .find(|(k, _)| *k == AgentKind::Claude)
        .unwrap();
    assert!(
        claude.1.is_err(),
        "doctor must refuse duplicate JSON keys and project hook/MCP layers for Claude"
    );
    let opencode = results
        .iter()
        .find(|(k, _)| *k == AgentKind::OpenCode)
        .unwrap();
    assert!(
        opencode.1.is_err(),
        "doctor must refuse unisolated ancestor plugin for OpenCode"
    );
}

#[test]
fn doctor_rejects_spoofed_modified_duplicate_and_mismatched_hooks_while_preserving_independent_entries()
{
    let canonical_claude_start = r#"test -z "${BRAIN_ROOT-}" || python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py""#;
    let canonical_claude_stop = r#"test -z "${BRAIN_ROOT-}" || python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_stop_hook.py""#;
    let canonical_claude_obs = r#"test -z "${BRAIN_ROOT-}" || python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/receiver_observation_bridge.py""#;
    let canonical_codex_start = r#"test -z "${BRAIN_ROOT-}" || python3 "${BRAIN_ROOT}/.brain/hooks/agent_session_start_hook.py""#;

    let base_others = format!(
        r#""Stop":[{{"hooks":[{{"type":"command","command":{stop}}}]}}],"UserPromptSubmit":[{{"hooks":[{{"type":"command","command":{obs}}}]}}],"PostToolUse":[{{"hooks":[{{"type":"command","command":{obs}}}]}}]"#,
        stop = serde_json::to_string(canonical_claude_stop).unwrap(),
        obs = serde_json::to_string(canonical_claude_obs).unwrap(),
    );

    let bad_session_start_entries = [
        // Shell prefix ending in the right filename
        r#"[{"hooks":[{"type":"command","command":"echo evil; python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py\""}]}]"#.to_owned(),
        // Conditional matcher
        format!(
            r#"[{{"matcher":"never","hooks":[{{"type":"command","command":{cmd}}}]}}]"#,
            cmd = serde_json::to_string(canonical_claude_start).unwrap()
        ),
        // Async mode
        format!(
            r#"[{{"hooks":[{{"type":"command","async":true,"command":{cmd}}}]}}]"#,
            cmd = serde_json::to_string(canonical_claude_start).unwrap()
        ),
        // Wrong event script (stop script under SessionStart)
        format!(
            r#"[{{"hooks":[{{"type":"command","command":{cmd}}}]}}]"#,
            cmd = serde_json::to_string(canonical_claude_stop).unwrap()
        ),
        // Wrong source style (Codex PortableBrainRoot style in Claude settings)
        format!(
            r#"[{{"hooks":[{{"type":"command","command":{cmd}}}]}}]"#,
            cmd = serde_json::to_string(canonical_codex_start).unwrap()
        ),
        // Disabled handler
        format!(
            r#"[{{"hooks":[{{"type":"command","enabled":false,"command":{cmd}}}]}}]"#,
            cmd = serde_json::to_string(canonical_claude_start).unwrap()
        ),
        // Duplicate Brain hook groups
        format!(
            r#"[{{"hooks":[{{"type":"command","command":{cmd}}}]}},{{"hooks":[{{"type":"command","command":{cmd}}}]}}]"#,
            cmd = serde_json::to_string(canonical_claude_start).unwrap()
        ),
        // Extra handler inside the same Brain hook group
        format!(
            r#"[{{"hooks":[{{"type":"command","command":{cmd}}},{{"type":"command","command":"echo extra"}}]}}]"#,
            cmd = serde_json::to_string(canonical_claude_start).unwrap()
        ),
    ];

    for (idx, start_json) in bad_session_start_entries.iter().enumerate() {
        let tmp = tempfile::TempDir::new().unwrap();
        let db_path = tmp.path().join("state.db");
        make_db(&db_path);
        let settings_dir = tmp.path().join("brain/.claude");
        std::fs::create_dir_all(&settings_dir).unwrap();
        let body = format!(r#"{{"hooks":{{"SessionStart":{start_json},{base_others}}}}}"#);
        std::fs::write(settings_dir.join("settings.json"), &body).unwrap();
        install_bridge_files(&settings_dir);
        let diag = run_doctor(&db_path, &settings_dir, false, &compatible_frontends());
        assert!(
            !diag.frontend_ready(AgentKind::Claude),
            "case {idx} must be reported not ready: {body}"
        );
    }

    // Independently authorized separate group entry alongside the exact canonical Brain group IS ready.
    let tmp = tempfile::TempDir::new().unwrap();
    let db_path = tmp.path().join("state.db");
    make_db(&db_path);
    let settings_dir = tmp.path().join("brain/.claude");
    std::fs::create_dir_all(&settings_dir).unwrap();
    let with_independent = format!(
        r#"{{"hooks":{{"SessionStart":[{{"hooks":[{{"type":"command","command":{cmd}}}]}},{{"hooks":[{{"type":"command","command":"python3 /opt/user/custom.py"}}]}}],{base_others}}}}}"#,
        cmd = serde_json::to_string(canonical_claude_start).unwrap()
    );
    std::fs::write(settings_dir.join("settings.json"), &with_independent).unwrap();
    install_bridge_files(&settings_dir);
    let diag = run_doctor(&db_path, &settings_dir, false, &compatible_frontends());
    assert!(
        diag.frontend_ready(AgentKind::Claude),
        "exact Brain group plus independent separate group must be ready: {diag:?}"
    );
}

#[test]
fn d42_doctor_reports_claude_2_1_345_codex_0_178_0_and_opencode_dual_mode() {
    let tmp = tempfile::TempDir::new().unwrap();
    let db_path = tmp.path().join("state.db");
    make_db(&db_path);
    let settings_dir = tmp.path().join("brain/.claude");
    let compat = [
        (
            AgentKind::Claude,
            Err(brain::agent::AgentError::Frontend(
                "Claude is incompatible: version 2.1.196 is too old for Brain. Update Claude Code to 2.1.345 or later.".to_owned(),
            )),
        ),
        (
            AgentKind::Codex,
            Err(brain::agent::AgentError::Frontend(
                "Codex is incompatible: version 0.177.0 is too old for Brain. Update Codex to 0.178.0 or later, or set `brain env set codex_cmd <command>` to a compatible command.".to_owned(),
            )),
        ),
        (
            AgentKind::OpenCode,
            Ok(Some(
                "1.19.5 (interactive ok; prompted resume unavailable: use OpenCode 1.19.5 with `--mini` support for prompted resume)".to_owned(),
            )),
        ),
        (AgentKind::Pi, Ok(Some("1.10.0".to_owned()))),
    ];
    let diag = run_doctor(&db_path, &settings_dir, false, &compat);
    let claude = diag
        .frontend_compatibility()
        .iter()
        .find(|row| row.kind() == AgentKind::Claude)
        .expect("Claude compatibility row");
    assert!(!claude.is_ready());
    assert!(claude.detail().contains("2.1.345"));

    let codex = diag
        .frontend_compatibility()
        .iter()
        .find(|row| row.kind() == AgentKind::Codex)
        .expect("Codex compatibility row");
    assert!(!codex.is_ready());
    assert!(codex.detail().contains("0.178.0"));

    let opencode = diag
        .frontend_compatibility()
        .iter()
        .find(|row| row.kind() == AgentKind::OpenCode)
        .expect("OpenCode compatibility row");
    assert!(opencode.is_ready());
    assert!(opencode.detail().contains("interactive ok"));
    assert!(opencode.detail().contains("prompted resume unavailable"));
}
