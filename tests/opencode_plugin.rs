use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const WORKSPACE_ID: &str = "11111111-1111-4111-8111-111111111111";

fn plugin_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/opencode_brain_plugin.js")
}

fn harness_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/opencode/plugin_harness.js")
}

fn available_runtimes() -> Vec<&'static str> {
    ["bun", "node"]
        .into_iter()
        .filter(|runtime| Command::new(runtime).arg("--version").output().is_ok())
        .collect()
}

#[cfg(unix)]
fn write_live_test_grant(
    instance_id: &str,
) -> (tempfile::TempDir, std::fs::File, PathBuf, String, PathBuf) {
    use fs2::FileExt as _;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let dir = tempfile::TempDir::new().expect("grant tempdir");
    let bundle = dir.path().join("bundle");
    let lifecycle = bundle.join("lifecycle");
    std::fs::create_dir_all(&lifecycle).expect("lifecycle dir");
    std::fs::set_permissions(&bundle, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&lifecycle, std::fs::Permissions::from_mode(0o700)).unwrap();
    let lock_path = bundle.join("owner.lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .expect("owner lock");
    lock.lock_exclusive().expect("lock owner.lock");
    let lock_meta = std::fs::metadata(&lock_path).expect("lock meta");
    let lock_id = format!("{}:{}", lock_meta.dev(), lock_meta.ino());
    let nonce = uuid::Uuid::new_v4().to_string();
    let grant_path = lifecycle.join("grant.json");
    let grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": nonce,
        "generation": 1,
        "role": "receiver",
        "owner_lock_id": lock_id,
        "workspace_id": WORKSPACE_ID,
        "actor_id": "member",
        "channel": "sms",
        "frontend": "opencode",
        "instance_id": instance_id,
        "pid": 42,
        "response_id": "job-7",
    });
    std::fs::write(&grant_path, serde_json::to_vec(&grant).unwrap()).unwrap();
    std::fs::set_permissions(&grant_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let scripts_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
    for name in [
        "agent_session_start_hook.py",
        "agent_session_stop_hook.py",
        "receiver_observation_bridge.py",
    ] {
        std::fs::copy(scripts_dir.join(name), lifecycle.join(name)).unwrap();
    }
    let state_db = dir.path().join("state.db");
    drop(brain::state::Db::open_path(&state_db).expect("open test state db"));
    (dir, lock, lifecycle, nonce, state_db)
}

fn run_harness(runtime: &str, scenario: &str, env: &[(OsString, OsString)]) -> Output {
    let instance_id = match scenario {
        "observations" | "resumed_observations" | "early_marker" => {
            "22222222-2222-4222-8222-222222222222"
        }
        _ => "shell-1",
    };
    let mut cmd = Command::new(runtime);
    cmd.arg(harness_path())
        .arg(plugin_path())
        .arg(scenario)
        .envs(env.iter().cloned());
    #[cfg(unix)]
    let _grant = if matches!(
        scenario,
        "observations" | "resumed_observations" | "early_marker" | "repeated_idle"
    ) {
        let (dir, lock, lifecycle, nonce, state_db) = write_live_test_grant(instance_id);
        if scenario != "repeated_idle" {
            // Let plugin_harness.js's captureHook intercept start/stop hooks
            // from `<root>/.brain/hooks/` while keeping the real observation bridge.
            let _ = std::fs::remove_file(lifecycle.join("agent_session_start_hook.py"));
            let _ = std::fs::remove_file(lifecycle.join("agent_session_stop_hook.py"));
            cmd.env("BRAIN_STATE_DB", &state_db);
        }
        cmd.env("BRAIN_LIFECYCLE_DIR", &lifecycle)
            .env("BRAIN_LAUNCH_NONCE", &nonce);
        Some((dir, lock))
    } else {
        None
    };
    cmd.output()
        .unwrap_or_else(|error| panic!("run {scenario} with {runtime}: {error}"))
}

fn assert_harness_succeeds(scenario: &str) {
    let runtimes = available_runtimes();
    assert!(
        !runtimes.is_empty(),
        "the OpenCode plugin harness requires Bun or Node"
    );
    for runtime in runtimes {
        let output = run_harness(runtime, scenario, &[]);
        assert!(
            output.status.success(),
            "{scenario} failed with {runtime}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn copy_hook(root: &Path, name: &str) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join(name);
    let destination = root.join(".brain/hooks").join(name);
    std::fs::create_dir_all(destination.parent().expect("hook parent")).unwrap();
    std::fs::copy(source, destination).unwrap();
}

fn register_pending_session(state_db: &Path) {
    let conn = rusqlite::Connection::open(state_db).unwrap();
    conn.execute(
        "INSERT INTO brain_sessions
           (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
            workspace_id, actor_id, channel, created_at, last_active_at)
         VALUES ('opencode', 'pending-opencode', 'shell-1', 42, 'test',
                 ?1, 'member', 'sms', 1, 1)",
        [WORKSPACE_ID],
    )
    .unwrap();
    conn.execute(
        "INSERT OR IGNORE INTO receiver_conversations
           (conversation_id, workspace_id, user_id, channel, conversation_key,
            created_at_unix_ms, updated_at_unix_ms)
         VALUES ('conv-1', ?1, 'member', 'sms', 'sms:conv-1', 1, 1)",
        [WORKSPACE_ID],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO receiver_session_registrations
           (workspace_id, conversation_id, agent_kind, actor_id, channel,
            brain_instance_id, registered_session_id)
         VALUES (?1, 'conv-1', 'opencode', 'member', 'sms', 'shell-1', 'pending-opencode')",
        [WORKSPACE_ID],
    )
    .unwrap();
}

fn env_pair(name: &str, value: impl AsRef<OsStr>) -> (OsString, OsString) {
    (OsString::from(name), value.as_ref().to_os_string())
}

#[test]
fn plugin_uses_supported_sdk_calls_and_resolves_root_child_and_resumed_sessions() {
    assert_harness_succeeds("roots");
}

#[test]
fn plugin_selects_only_the_newest_completed_eligible_assistant_text() {
    assert_harness_succeeds("completion");
}

#[test]
fn plugin_logs_lookup_response_and_hook_failures_without_emitting_completion() {
    assert_harness_succeeds("errors");
}

#[test]
fn plugin_sends_payload_only_over_stdin_with_a_minimal_safe_environment() {
    assert_harness_succeeds("safety");
}

#[test]
fn plugin_records_receiver_acceptance_and_progress_from_incremental_events_only() {
    assert_harness_succeeds("observations");
}

#[test]
fn plugin_records_resumed_root_evidence_from_supported_session_updates() {
    assert_harness_succeeds("resumed_observations");
}

#[test]
fn plugin_accepts_early_marker_on_seeded_resume_before_session_update() {
    assert_harness_succeeds("early_marker");
}

#[test]
fn repeated_idle_events_leave_one_response_artifact_through_the_real_bridge() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("family");
    let state_db = temporary.path().join("state.db");
    let response_dir = temporary.path().join("responses");
    copy_hook(&root, "agent_session_start_hook.py");
    copy_hook(&root, "agent_session_stop_hook.py");
    drop(brain::state::Db::open_path(&state_db).unwrap());
    register_pending_session(&state_db);

    let env = vec![
        env_pair("BRAIN_WORKSPACE_ID", WORKSPACE_ID),
        env_pair("BRAIN_WORKSPACE", "family"),
        env_pair("BRAIN_ROOT", &root),
        env_pair("BRAIN_ACTOR_ID", "member"),
        env_pair("BRAIN_CHANNEL", "sms"),
        env_pair("BRAIN_AGENT_KIND", "opencode"),
        env_pair("BRAIN_INSTANCE_ID", "shell-1"),
        env_pair("BRAIN_PID", "42"),
        env_pair("BRAIN_STATE_DB", &state_db),
        env_pair("BRAIN_RESPONSE_DIR", &response_dir),
        env_pair("BRAIN_RESPONSE_ID", "job-7"),
    ];
    let runtimes = available_runtimes();
    assert!(
        !runtimes.is_empty(),
        "the OpenCode plugin harness requires Bun or Node"
    );
    let output = run_harness(runtimes[0], "repeated_idle", &env);
    assert!(
        output.status.success(),
        "real bridge scenario failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let response_files = std::fs::read_dir(&response_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    assert_eq!(response_files, [OsString::from("job-7.json")]);
    let response: serde_json::Value =
        serde_json::from_slice(&std::fs::read(response_dir.join("job-7.json")).unwrap()).unwrap();
    assert_eq!(response["session_id"], "root-real");
    assert_eq!(response["frontend"], "opencode");
    assert_eq!(response["message"], "Completed once");

    let connection = rusqlite::Connection::open(state_db).unwrap();
    let current: (Option<i64>, String) = connection
        .query_row(
            "SELECT locked_pid, completion_status FROM brain_sessions
             WHERE agent_kind = 'opencode' AND agent_session_id = 'root-real'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let prior_lock: Option<i64> = connection
        .query_row(
            "SELECT locked_pid FROM brain_sessions
             WHERE agent_kind = 'opencode' AND agent_session_id = 'pending-opencode'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(current, (Some(42), "completed".to_owned()));
    assert_eq!(prior_lock, None);
}

#[cfg(unix)]
#[test]
fn revoked_grant_blocks_opencode_plugin_hook_dispatch() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("family");
    let state_db = temporary.path().join("state.db");
    let response_dir = temporary.path().join("responses");
    copy_hook(&root, "agent_session_start_hook.py");
    copy_hook(&root, "agent_session_stop_hook.py");
    drop(brain::state::Db::open_path(&state_db).unwrap());
    register_pending_session(&state_db);

    let (_dir, _lock, lifecycle, nonce, _grant_db) = write_live_test_grant("shell-1");
    std::fs::remove_file(lifecycle.join("grant.json")).unwrap();
    let runtimes = available_runtimes();
    assert!(!runtimes.is_empty());
    let _output = Command::new(runtimes[0])
        .arg(harness_path())
        .arg(plugin_path())
        .arg("repeated_idle")
        .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
        .env("BRAIN_WORKSPACE", "family")
        .env("BRAIN_ROOT", &root)
        .env("BRAIN_ACTOR_ID", "member")
        .env("BRAIN_CHANNEL", "sms")
        .env("BRAIN_AGENT_KIND", "opencode")
        .env("BRAIN_INSTANCE_ID", "shell-1")
        .env("BRAIN_PID", "42")
        .env("BRAIN_STATE_DB", &state_db)
        .env("BRAIN_RESPONSE_DIR", &response_dir)
        .env("BRAIN_RESPONSE_ID", "job-7")
        .env("BRAIN_LIFECYCLE_DIR", &lifecycle)
        .env("BRAIN_LAUNCH_NONCE", &nonce)
        .output()
        .expect("run revoked opencode plugin");
    assert!(
        !response_dir.join("job-7.json").exists(),
        "OpenCode plugin must not publish completion artifact when grant.json is revoked"
    );
}

#[cfg(unix)]
#[test]
fn plugin_load_without_grant_nonce_or_lock_never_creates_ready_marker() {
    let temporary = tempfile::tempdir().unwrap();
    let lifecycle = temporary.path().join("lifecycle");
    std::fs::create_dir_all(&lifecycle).unwrap();
    let runtimes = available_runtimes();
    assert!(!runtimes.is_empty());
    let script = format!(
        "import({:?}).then(m => m.BrainPlugin({{ client: {{}}, directory: {:?} }}))",
        format!("file://{}", plugin_path().display()),
        temporary.path().display()
    );
    let output = Command::new(runtimes[0])
        .args(["--input-type=module", "-e", &script])
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("BRAIN_LIFECYCLE_DIR", &lifecycle)
        .output()
        .expect("import opencode plugin with lifecycle dir only");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !lifecycle.join("ready").exists(),
        "OpenCode plugin must NEVER create ready marker on load without grant, nonce, or DB authority"
    );
}

#[cfg(unix)]
#[test]
fn plugin_rejects_missing_nonce_and_orphan_owner_lock_without_writing_ready() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("family");
    let state_db = temporary.path().join("state.db");
    let response_dir = temporary.path().join("responses");
    copy_hook(&root, "agent_session_start_hook.py");
    copy_hook(&root, "agent_session_stop_hook.py");
    drop(brain::state::Db::open_path(&state_db).unwrap());
    register_pending_session(&state_db);

    let (_dir, lock, lifecycle, nonce, _grant_db) = write_live_test_grant("shell-1");
    let runtimes = available_runtimes();
    assert!(!runtimes.is_empty());

    // 1. Missing BRAIN_LAUNCH_NONCE must block ready and completion.
    let _out1 = Command::new(runtimes[0])
        .arg(harness_path())
        .arg(plugin_path())
        .arg("repeated_idle")
        .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
        .env("BRAIN_WORKSPACE", "family")
        .env("BRAIN_ROOT", &root)
        .env("BRAIN_ACTOR_ID", "member")
        .env("BRAIN_CHANNEL", "sms")
        .env("BRAIN_AGENT_KIND", "opencode")
        .env("BRAIN_INSTANCE_ID", "shell-1")
        .env("BRAIN_PID", "42")
        .env("BRAIN_STATE_DB", &state_db)
        .env("BRAIN_RESPONSE_DIR", &response_dir)
        .env("BRAIN_RESPONSE_ID", "job-7")
        .env("BRAIN_LIFECYCLE_DIR", &lifecycle)
        .env_remove("BRAIN_LAUNCH_NONCE")
        .output()
        .expect("run opencode plugin without nonce");
    assert!(!lifecycle.join("ready").exists(), "missing nonce must not create ready");
    assert!(!response_dir.join("job-7.json").exists(), "missing nonce must not publish response");

    // 2. Orphan owner.lock (drop lock guard so flock is NOT held) must block ready and completion.
    drop(lock);
    let _out2 = Command::new(runtimes[0])
        .arg(harness_path())
        .arg(plugin_path())
        .arg("repeated_idle")
        .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
        .env("BRAIN_WORKSPACE", "family")
        .env("BRAIN_ROOT", &root)
        .env("BRAIN_ACTOR_ID", "member")
        .env("BRAIN_CHANNEL", "sms")
        .env("BRAIN_AGENT_KIND", "opencode")
        .env("BRAIN_INSTANCE_ID", "shell-1")
        .env("BRAIN_PID", "42")
        .env("BRAIN_STATE_DB", &state_db)
        .env("BRAIN_RESPONSE_DIR", &response_dir)
        .env("BRAIN_RESPONSE_ID", "job-7")
        .env("BRAIN_LIFECYCLE_DIR", &lifecycle)
        .env("BRAIN_LAUNCH_NONCE", &nonce)
        .output()
        .expect("run opencode plugin with orphan lock");
    assert!(!lifecycle.join("ready").exists(), "orphan owner.lock must not create ready");
    assert!(!response_dir.join("job-7.json").exists(), "orphan owner.lock must not publish response");
}

#[cfg(unix)]
#[test]
fn plugin_rejects_delayed_callback_across_revoke_and_reopen() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("family");
    let state_db = temporary.path().join("state.db");
    let response_dir = temporary.path().join("responses");
    copy_hook(&root, "agent_session_start_hook.py");
    copy_hook(&root, "agent_session_stop_hook.py");
    drop(brain::state::Db::open_path(&state_db).unwrap());
    register_pending_session(&state_db);

    let (_dir1, _lock1, lifecycle1, nonce1, _db1) = write_live_test_grant("shell-1");
    std::fs::remove_file(lifecycle1.join("grant.json")).unwrap();
    let (_dir2, _lock2, lifecycle2, nonce2, _db2) = write_live_test_grant("shell-1");
    assert_ne!(nonce1, nonce2);

    let runtimes = available_runtimes();
    assert!(!runtimes.is_empty());

    // Delayed callback from revoked launch 1 targeting old lifecycle1.
    let _out1 = Command::new(runtimes[0])
        .arg(harness_path())
        .arg(plugin_path())
        .arg("repeated_idle")
        .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
        .env("BRAIN_WORKSPACE", "family")
        .env("BRAIN_ROOT", &root)
        .env("BRAIN_ACTOR_ID", "member")
        .env("BRAIN_CHANNEL", "sms")
        .env("BRAIN_AGENT_KIND", "opencode")
        .env("BRAIN_INSTANCE_ID", "shell-1")
        .env("BRAIN_PID", "42")
        .env("BRAIN_STATE_DB", &state_db)
        .env("BRAIN_RESPONSE_DIR", &response_dir)
        .env("BRAIN_RESPONSE_ID", "job-7")
        .env("BRAIN_LIFECYCLE_DIR", &lifecycle1)
        .env("BRAIN_LAUNCH_NONCE", &nonce1)
        .output()
        .expect("run delayed revoked callback");
    assert!(!lifecycle1.join("ready").exists());
    assert!(!lifecycle2.join("ready").exists());
    assert!(!response_dir.join("job-7.json").exists());

    // Delayed callback carrying old nonce1 against reopened lifecycle2.
    let _out2 = Command::new(runtimes[0])
        .arg(harness_path())
        .arg(plugin_path())
        .arg("repeated_idle")
        .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
        .env("BRAIN_WORKSPACE", "family")
        .env("BRAIN_ROOT", &root)
        .env("BRAIN_ACTOR_ID", "member")
        .env("BRAIN_CHANNEL", "sms")
        .env("BRAIN_AGENT_KIND", "opencode")
        .env("BRAIN_INSTANCE_ID", "shell-1")
        .env("BRAIN_PID", "42")
        .env("BRAIN_STATE_DB", &state_db)
        .env("BRAIN_RESPONSE_DIR", &response_dir)
        .env("BRAIN_RESPONSE_ID", "job-7")
        .env("BRAIN_LIFECYCLE_DIR", &lifecycle2)
        .env("BRAIN_LAUNCH_NONCE", &nonce1)
        .output()
        .expect("run stale nonce against reopened lifecycle");
    assert!(!lifecycle2.join("ready").exists());
    assert!(!response_dir.join("job-7.json").exists());
}

#[cfg(unix)]
#[test]
fn interactive_fresh_opencode_binds_on_created_and_publishes_ready_on_busy() {
    use fs2::FileExt as _;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let runtimes = available_runtimes();
    assert!(!runtimes.is_empty());

    for trigger in ["busy", "idle"] {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("interactive-ws");
        let state_db = temporary.path().join("state.db");
        let response_dir = temporary.path().join("responses");
        let bundle = temporary.path().join("bundle");
        let lifecycle = bundle.join("lifecycle");
        std::fs::create_dir_all(&lifecycle).unwrap();
        std::fs::set_permissions(&bundle, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&lifecycle, std::fs::Permissions::from_mode(0o700)).unwrap();
        for name in [
            "agent_session_start_hook.py",
            "agent_session_stop_hook.py",
            "receiver_observation_bridge.py",
        ] {
            std::fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts").join(name),
                lifecycle.join(name),
            )
            .unwrap();
        }
        drop(brain::state::Db::open_path(&state_db).unwrap());
        {
            let conn = rusqlite::Connection::open(&state_db).unwrap();
            conn.execute(
                "INSERT INTO brain_sessions
                   (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
                    workspace_id, actor_id, channel, created_at, last_active_at)
                 VALUES ('opencode', 'pending-interactive', 'manual-1', 42, 'test',
                         ?1, 'member', 'interactive', 1, 1)",
                [WORKSPACE_ID],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO manual_sessions
                   (manual_session_id, agent_kind, agent_session_id, workspace_id,
                    actor_id, channel, title, position, role)
                 VALUES ('manual-1', 'opencode', 'pending-interactive', ?1,
                         'member', 'interactive', 'Brain', 0, 'main')",
                [WORKSPACE_ID],
            )
            .unwrap();
        }
        let lock_path = bundle.join("owner.lock");
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();
        lock.lock_exclusive().unwrap();
        let lock_meta = std::fs::metadata(&lock_path).unwrap();
        let lock_id = format!("{}:{}", lock_meta.dev(), lock_meta.ino());
        let nonce = uuid::Uuid::new_v4().to_string();
        let grant = serde_json::json!({
            "schema_version": 1,
            "launch_nonce": nonce,
            "generation": 1,
            "role": "manual",
            "owner_lock_id": lock_id,
            "workspace_id": WORKSPACE_ID,
            "actor_id": "member",
            "channel": "interactive",
            "frontend": "opencode",
            "instance_id": "manual-1",
            "pid": 42,
            "expected_native_id": "pending-interactive",
        });
        let grant_path = lifecycle.join("grant.json");
        std::fs::write(&grant_path, serde_json::to_vec(&grant).unwrap()).unwrap();
        std::fs::set_permissions(&grant_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        let output = Command::new(runtimes[0])
            .arg(harness_path())
            .arg(plugin_path())
            .arg("interactive_deferred_ready")
            .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
            .env("BRAIN_WORKSPACE", "interactive-ws")
            .env("BRAIN_ROOT", &root)
            .env("BRAIN_ACTOR_ID", "member")
            .env("BRAIN_CHANNEL", "interactive")
            .env("BRAIN_AGENT_KIND", "opencode")
            .env("BRAIN_INSTANCE_ID", "manual-1")
            .env("BRAIN_PID", "42")
            .env("BRAIN_STATE_DB", &state_db)
            .env("BRAIN_RESPONSE_DIR", &response_dir)
            .env("BRAIN_RESPONSE_ID", "resp-1")
            .env("BRAIN_LIFECYCLE_DIR", &lifecycle)
            .env("BRAIN_LAUNCH_NONCE", &nonce)
            .env("TEST_READY_TRIGGER", trigger)
            .output()
            .expect("run interactive_deferred_ready");
        assert!(
            output.status.success(),
            "interactive_deferred_ready ({trigger}) failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );

        let conn = rusqlite::Connection::open(&state_db).unwrap();
        let mapped: String = conn
            .query_row(
                "SELECT agent_session_id FROM manual_sessions WHERE manual_session_id = 'manual-1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(mapped, "root-interactive");
        let locked: Option<i64> = conn
            .query_row(
                "SELECT locked_pid FROM brain_sessions WHERE agent_session_id = 'root-interactive'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(locked, Some(42));
        drop(lock);
    }
}
