const FAMILY_ID: &str = "11111111-1111-4111-8111-111111111111";
const PLUGIN: &str = ".brain/hooks/opencode_brain_plugin.js";
const LEGACY_PLUGIN: &str = ".opencode/plugins/brain.js";
const LAST_WITH_OPENCODE: &str = "0.122.100";

fn frozen(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/startup_migration/assets/v0_122_100")
            .join(name),
    )
    .unwrap_or_else(|error| panic!("frozen 0.122.100 asset {name}: {error}"))
}

fn succeeded(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn registry_path(fixture: &Fixture) -> PathBuf {
    fixture.xdg_config.join("brain/env.json")
}

fn registry(fixture: &Fixture) -> Value {
    serde_json::from_slice(&std::fs::read(registry_path(fixture)).unwrap()).unwrap()
}

fn set_family_env(fixture: &Fixture, env: &Value) {
    let mut document = registry(fixture);
    document["workspaces"]["family"]["env"] = env.clone();
    std::fs::write(
        registry_path(fixture),
        serde_json::to_vec_pretty(&document).unwrap(),
    )
    .unwrap();
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A machine as Brain 0.122.100 left it, reached through this binary's own
/// `down`, so every other managed file is exactly what that version installs.
fn machine_on_the_last_opencode_release() -> Fixture {
    let fixture = Fixture::new();
    succeeded(&fixture.run(&["workspace", "list"]));
    succeeded(&fixture.acknowledged_down(LAST_WITH_OPENCODE));
    fixture
}

#[test]
fn upgrading_removes_every_installed_opencode_artifact_brain_owns() {
    let fixture = machine_on_the_last_opencode_release();
    for root in [&fixture.family, &fixture.work] {
        assert_eq!(
            std::fs::read(root.join(PLUGIN)).unwrap(),
            frozen("opencode_brain_plugin.js"),
            "the fixture must start with the plugin installed"
        );
        assert!(
            root.join(".opencode/skills/todo").is_symlink(),
            "the fixture must start with the skill links installed"
        );
        write(&root.join(LEGACY_PLUGIN), &frozen("opencode_brain_plugin.js"));
    }

    succeeded(&fixture.run(&["workspace", "list"]));

    for root in [&fixture.family, &fixture.work] {
        assert!(!root.join(PLUGIN).exists());
        assert!(!root.join(".opencode").exists());
        assert!(root.join(".claude/skills/todo").is_symlink());
        assert!(root.join(".codex/skills/todo").is_symlink());
        assert!(root.join(".brain/hooks/pi_brain_extension.ts").is_file());
    }
}

#[test]
fn upgrading_keeps_everything_in_dot_opencode_that_brain_did_not_write() {
    let fixture = machine_on_the_last_opencode_release();
    let root = &fixture.family;
    write(&root.join(".opencode/package.json"), b"{}\n");
    write(&root.join(".opencode/plugins/mine.js"), b"// mine\n");
    write(&root.join(".opencode/skills/mine/SKILL.md"), b"# mine\n");
    std::os::unix::fs::symlink("/tmp/elsewhere", root.join(".opencode/skills/linked")).unwrap();

    succeeded(&fixture.run(&["workspace", "list"]));

    assert!(root.join(".opencode/package.json").is_file());
    assert!(root.join(".opencode/plugins/mine.js").is_file());
    assert!(root.join(".opencode/skills/mine/SKILL.md").is_file());
    assert!(root.join(".opencode/skills/linked").is_symlink());
    assert!(!root.join(".opencode/skills/todo").is_symlink());
}

#[test]
fn an_edited_plugin_is_left_in_place_and_never_blocks_startup() {
    let fixture = machine_on_the_last_opencode_release();
    let edited = b"// Brain lifecycle bridge for OpenCode.\n// my own edit\n";
    write(&fixture.family.join(PLUGIN), edited);

    let output = fixture.run(&["workspace", "list"]);

    succeeded(&output);
    assert_eq!(std::fs::read(fixture.family.join(PLUGIN)).unwrap(), edited);
    assert!(!fixture.work.join(PLUGIN).exists());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("opencode_brain_plugin.js"), "{stderr}");
}

#[test]
fn a_symlinked_opencode_directory_is_never_followed() {
    let fixture = machine_on_the_last_opencode_release();
    let outside = fixture.home.join("outside");
    std::fs::rename(fixture.family.join(".opencode"), &outside).unwrap();
    write(
        &outside.join("plugins/brain.js"),
        &frozen("opencode_brain_plugin.js"),
    );
    std::os::unix::fs::symlink(&outside, fixture.family.join(".opencode")).unwrap();

    succeeded(&fixture.run(&["workspace", "list"]));

    assert!(outside.join("plugins/brain.js").is_file());
    assert!(outside.join("skills/todo").is_symlink());
    assert!(fixture.family.join(".opencode").is_symlink());
}

#[test]
fn upgrading_clears_opencode_env_values_and_says_what_launches_now() {
    let fixture = machine_on_the_last_opencode_release();
    set_family_env(
        &fixture,
        &json!({
            "opencode_cmd": "opencode --model private-model",
            "default_agent_frontend": "Open-Code",
            "codex_cmd": "codex --model kept"
        }),
    );

    let output = fixture.run(&["workspace", "list"]);

    succeeded(&output);
    assert_eq!(
        registry(&fixture)["workspaces"]["family"]["env"],
        json!({"codex_cmd": "codex --model kept"})
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("family"), "{stderr}");
    assert!(stderr.contains("Claude"), "{stderr}");
    assert!(stderr.contains("default_agent_frontend"), "{stderr}");
    assert!(!stderr.contains("private-model"), "{stderr}");

    let quiet = fixture.run(&["workspace", "list"]);
    succeeded(&quiet);
    assert!(
        !String::from_utf8_lossy(&quiet.stderr).contains("OpenCode"),
        "a clean machine must not repeat the notice: {}",
        String::from_utf8_lossy(&quiet.stderr)
    );
}

#[test]
fn upgrading_leaves_other_default_frontends_alone() {
    let fixture = machine_on_the_last_opencode_release();
    set_family_env(&fixture, &json!({"default_agent_frontend": "pi"}));

    succeeded(&fixture.run(&["workspace", "list"]));

    assert_eq!(
        registry(&fixture)["workspaces"]["family"]["env"],
        json!({"default_agent_frontend": "pi"})
    );
}

#[test]
fn downgrading_restores_the_env_values_the_upgrade_cleared() {
    let fixture = machine_on_the_last_opencode_release();
    let original = json!({
        "opencode_cmd": "opencode --model saved",
        "default_agent_frontend": "opencode"
    });
    set_family_env(&fixture, &original);
    succeeded(&fixture.run(&["workspace", "list"]));
    assert_eq!(registry(&fixture)["workspaces"]["family"]["env"], json!({}));
    let backup = fixture
        .xdg_config
        .join("brain/migrations/opencode-frontend.json");
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777,
            0o600,
            "the backup can hold a private command line"
        );
    }

    succeeded(&fixture.acknowledged_down(LAST_WITH_OPENCODE));

    assert_eq!(registry(&fixture)["workspaces"]["family"]["env"], original);
    assert!(!backup.exists());
}

#[test]
fn downgrading_never_overwrites_a_frontend_chosen_after_the_upgrade() {
    let fixture = machine_on_the_last_opencode_release();
    set_family_env(
        &fixture,
        &json!({"opencode_cmd": "opencode-old", "default_agent_frontend": "opencode"}),
    );
    succeeded(&fixture.run(&["workspace", "list"]));
    set_family_env(&fixture, &json!({"default_agent_frontend": "codex"}));

    succeeded(&fixture.acknowledged_down(LAST_WITH_OPENCODE));

    assert_eq!(
        registry(&fixture)["workspaces"]["family"]["env"],
        json!({"opencode_cmd": "opencode-old", "default_agent_frontend": "codex"})
    );
}

#[test]
fn downgrading_restores_the_exact_managed_files_and_skill_links() {
    let fixture = machine_on_the_last_opencode_release();
    succeeded(&fixture.run(&["workspace", "list"]));

    for _ in 0..2 {
        succeeded(&fixture.acknowledged_down(LAST_WITH_OPENCODE));
        for root in [&fixture.family, &fixture.work] {
            for name in [
                "opencode_brain_plugin.js",
                "agent_session_start_hook.py",
                "receiver_observation_bridge.py",
            ] {
                assert_eq!(
                    std::fs::read(root.join(".brain/hooks").join(name)).unwrap(),
                    frozen(name),
                    "{name}"
                );
            }
            assert_eq!(
                std::fs::read_link(root.join(".opencode/skills/todo")).unwrap(),
                Path::new("../../.agents/skills/todo")
            );
        }
    }
}

fn seed_saved_sessions(fixture: &Fixture) -> PathBuf {
    let state = fixture.state_db(FAMILY_ID);
    let connection = rusqlite::Connection::open(&state).unwrap();
    connection
        .execute_batch(&format!(
            "INSERT INTO brain_sessions
               (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
                workspace_id, actor_id, channel, created_at, last_active_at)
             VALUES ('opencode', 'oc-native', 'oc-manual', NULL, 'fresh',
                     '{FAMILY_ID}', 'pablo', 'interactive', 1, 2),
                    ('claude', 'claude-native', 'claude-manual', NULL, 'fresh',
                     '{FAMILY_ID}', 'pablo', 'interactive', 3, 4);
             INSERT INTO manual_sessions
               (manual_session_id, agent_kind, agent_session_id, workspace_id,
                actor_id, channel, title, position, role)
             VALUES ('oc-manual', 'opencode', 'oc-native',
                     '{FAMILY_ID}', 'pablo', 'interactive', 'Research', 0, 'main'),
                    ('claude-manual', 'claude', 'claude-native',
                     '{FAMILY_ID}', 'pablo', 'interactive', 'Brain', 0, 'main');
             INSERT INTO receiver_conversations
               (conversation_id, workspace_id, user_id, channel, conversation_key,
                transcript_markdown, agent_kind, agent_session_id,
                created_at_unix_ms, updated_at_unix_ms)
             VALUES ('conversation-1', '{FAMILY_ID}', 'pablo', 'email', 'thread-1',
                     'the transcript', 'opencode', 'oc-receiver', 5, 6);
             INSERT INTO receiver_session_registrations
               (workspace_id, conversation_id, agent_kind, actor_id, channel,
                brain_instance_id, registered_session_id, actual_session_id)
             VALUES ('{FAMILY_ID}', 'conversation-1', 'opencode', 'pablo', 'email',
                     'oc-instance', 'oc-receiver', NULL);"
        ))
        .unwrap();
    state
}

fn rows(state: &Path, sql: &str) -> Vec<String> {
    rusqlite::Connection::open(state)
        .unwrap()
        .prepare(sql)
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

const SAVED: [&str; 4] = [
    "SELECT json_array(agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
        workspace_id, actor_id, channel, created_at, last_active_at, completion_status)
     FROM brain_sessions ORDER BY agent_kind",
    "SELECT json_array(manual_session_id, agent_kind, agent_session_id, workspace_id, actor_id,
        channel, title, position, role) FROM manual_sessions ORDER BY agent_kind",
    "SELECT json_array(conversation_id, transcript_markdown, agent_kind, agent_session_id,
        updated_at_unix_ms) FROM receiver_conversations",
    "SELECT json_array(conversation_id, agent_kind, brain_instance_id, registered_session_id,
        actual_session_id) FROM receiver_session_registrations",
];

#[test]
fn upgrading_retires_saved_opencode_sessions_and_downgrading_restores_them() {
    let fixture = Fixture::new();
    succeeded(&fixture.run(&["workspace", "list"]));
    let state = fixture.state_db(FAMILY_ID);
    drop(
        brain::state::Db::open_path_with_legacy_identity(&state, FAMILY_ID, "pablo").unwrap(),
    );
    succeeded(&fixture.acknowledged_down(LAST_WITH_OPENCODE));
    seed_saved_sessions(&fixture);
    let before = SAVED.map(|sql| rows(&state, sql));

    succeeded(&fixture.run(&["workspace", "list"]));

    assert_eq!(
        rows(&state, "SELECT agent_kind FROM brain_sessions"),
        ["claude"]
    );
    assert_eq!(
        rows(&state, "SELECT agent_kind FROM manual_sessions"),
        ["claude"]
    );
    assert_eq!(
        rows(
            &state,
            "SELECT json_array(transcript_markdown, agent_kind, agent_session_id)
             FROM receiver_conversations"
        ),
        [r#"["the transcript",null,null]"#],
        "a conversation keeps its transcript and starts a new agent session"
    );
    assert!(rows(&state, SAVED[3]).is_empty());

    for _ in 0..2 {
        succeeded(&fixture.acknowledged_down(LAST_WITH_OPENCODE));
        assert_eq!(SAVED.map(|sql| rows(&state, sql)), before);
    }

    succeeded(&fixture.run(&["workspace", "list"]));
    succeeded(&fixture.acknowledged_down(LAST_WITH_OPENCODE));
    assert_eq!(
        SAVED.map(|sql| rows(&state, sql)),
        before,
        "a second round trip loses nothing"
    );
}
