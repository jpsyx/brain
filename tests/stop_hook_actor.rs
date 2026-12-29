use std::io::Write;
mod owned {
    use brain::ownership::schema::Record;
    include!("support/ownership_grant.rs");
}

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const WORKSPACE_ID: &str = "11111111-1111-4111-8111-111111111111";

#[path = "stop_hook_actor/contracts.rs"]
mod contracts;
#[path = "stop_hook_actor/ordering.rs"]
mod ordering;

fn hook_script(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join(name)
}

fn register_session(state_db: &Path, agent_kind: &str, session_id: &str, instance: &str) {
    let conn = rusqlite::Connection::open(state_db).unwrap();
    conn.execute(
        "INSERT INTO brain_sessions
           (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
            workspace_id, actor_id, channel, created_at, last_active_at)
         VALUES (?1, ?2, ?3, 42, 'test', ?4, 'member', 'sms', 1, 1)",
        rusqlite::params![agent_kind, session_id, instance, WORKSPACE_ID],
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
        "INSERT OR REPLACE INTO receiver_session_registrations
           (workspace_id, conversation_id, agent_kind, actor_id, channel,
            brain_instance_id, registered_session_id)
         VALUES (?1, 'conv-1', ?2, 'member', 'sms', ?3, ?4)",
        rusqlite::params![WORKSPACE_ID, agent_kind, instance, session_id],
    )
    .unwrap();
}

fn attributed_hook_command(
    script: &str,
    state_db: &Path,
    response_dir: &Path,
    agent_kind: &str,
    instance: &str,
    response_id: &str,
) -> Command {
    let mut command = Command::new("python3");
    command.arg(hook_script(script));
    attributed_command(
        command,
        state_db,
        response_dir,
        agent_kind,
        instance,
        response_id,
    )
}

fn attributed_command(
    mut command: Command,
    state_db: &Path,
    response_dir: &Path,
    agent_kind: &str,
    instance: &str,
    response_id: &str,
) -> Command {
    command
        .env("BRAIN_RESPONSE_DIR", response_dir)
        .env("BRAIN_RESPONSE_ID", response_id)
        .env("BRAIN_STATE_DB", state_db)
        .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
        .env("BRAIN_WORKSPACE", "family")
        .env("BRAIN_ROOT", "/tmp/family")
        .env("BRAIN_AGENT_KIND", agent_kind)
        .env("BRAIN_INSTANCE_ID", instance)
        .env("BRAIN_PID", "42")
        .env("BRAIN_ACTOR_ID", "member")
        .env("BRAIN_CHANNEL", "sms");
    command
}

struct TestGrantGuard {
    _dir: tempfile::TempDir,
    _lock: std::fs::File,
}

#[cfg(unix)]
fn attach_live_test_grant(command: &mut Command) -> Option<TestGrantGuard> {
    use fs2::FileExt as _;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let mut env_map = std::collections::HashMap::<String, String>::new();
    for (k, v) in command.get_envs() {
        if let (Some(k), Some(v)) = (k.to_str(), v.and_then(|v| v.to_str())) {
            env_map.insert(k.to_owned(), v.to_owned());
        }
    }
    if env_map.contains_key("BRAIN_LIFECYCLE_DIR") || env_map.contains_key("BRAIN_LAUNCH_NONCE") {
        return None;
    }
    let workspace_id = env_map.get("BRAIN_WORKSPACE_ID")?.clone();
    let actor_id = env_map.get("BRAIN_ACTOR_ID")?.clone();
    let channel = env_map.get("BRAIN_CHANNEL")?.clone();
    let frontend = env_map.get("BRAIN_AGENT_KIND")?.clone();
    let instance_id = env_map.get("BRAIN_INSTANCE_ID").cloned();
    let pid = env_map
        .get("BRAIN_PID")
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(42);
    let response_id = env_map.get("BRAIN_RESPONSE_ID").cloned();
    let role = if channel != "interactive" {
        "receiver"
    } else if instance_id.is_none() {
        "skill"
    } else {
        "manual"
    };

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
    let nonce = "test-stop-hook-nonce";
    let grant_path = lifecycle.join("grant.json");
    let mut grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": nonce,
        "generation": 1,
        "role": role,
        "owner_lock_id": lock_id,
        "workspace_id": workspace_id,
        "actor_id": actor_id,
        "channel": channel,
        "frontend": frontend,
        "instance_id": instance_id,
        "pid": pid,
        "response_id": response_id,
    });
    owned::own_grant(&lifecycle, &mut grant);
    std::fs::write(&grant_path, serde_json::to_vec(&grant).unwrap()).unwrap();
    std::fs::set_permissions(&grant_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    command.env("BRAIN_LIFECYCLE_DIR", &lifecycle);
    command.env("BRAIN_LAUNCH_NONCE", nonce);
    Some(TestGrantGuard {
        _dir: dir,
        _lock: lock,
    })
}

fn spawn_hook(mut command: Command, input: &serde_json::Value) -> (Child, Option<TestGrantGuard>) {
    #[cfg(unix)]
    let guard = attach_live_test_grant(&mut command);
    #[cfg(not(unix))]
    let guard = None;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    drop(child.stdin.take());
    (child, guard)
}

fn run_hook(command: Command, input: &serde_json::Value) -> std::process::Output {
    let (child, _guard) = spawn_hook(command, input);
    child.wait_with_output().unwrap()
}

fn completion_status(state_db: &Path, session_id: &str) -> String {
    rusqlite::Connection::open(state_db)
        .unwrap()
        .query_row(
            "SELECT completion_status FROM brain_sessions WHERE agent_session_id = ?1",
            [session_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn codex_completion_uses_the_job_response_id_and_preserves_actor_context() {
    let temp = tempfile::tempdir().unwrap();
    let temporary_root = temp.path().canonicalize().unwrap();
    let response_dir = temporary_root.join("responses");
    let state_db = temporary_root.join("state.db");
    drop(brain::state::Db::open_path(&state_db).unwrap());
    let connection = rusqlite::Connection::open(&state_db).unwrap();
    connection
        .execute(
            "INSERT INTO brain_sessions
               (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
                workspace_id, actor_id, channel, created_at, last_active_at)
             VALUES ('codex', 'codex-thread-9', 'shell-1', 42, 'test',
                     '11111111-1111-4111-8111-111111111111', 'member', 'sms', 1, 1)",
            [],
        )
        .unwrap();
    let command = attributed_hook_command(
        "agent_session_stop_hook.py",
        &state_db,
        &response_dir,
        "codex",
        "shell-1",
        "job-7",
    );
    let output = run_hook(
        command,
        &serde_json::json!({
            "thread_id": "codex-thread-9",
            "last_assistant_message": "Done"
        }),
    );
    assert!(output.status.success());

    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(response_dir.join("job-7.json")).unwrap()).unwrap();
    assert_eq!(value["session_id"], "codex-thread-9");
    assert_eq!(value["response_id"], "job-7");
    assert_eq!(value["frontend"], "codex");
    assert_eq!(
        value["workspace_id"],
        "11111111-1111-4111-8111-111111111111"
    );
    assert_eq!(value["actor_id"], "member");
    assert_eq!(value["channel"], "sms");
    assert_eq!(value["completion_status"], "completed");
    let status: String = connection
        .query_row(
            "SELECT completion_status FROM brain_sessions
             WHERE agent_kind = 'codex' AND agent_session_id = 'codex-thread-9'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status, "completed");
}

#[test]
fn stop_completion_rechecks_the_locked_lineage_after_session_start_rotation() {
    const PAUSE_AFTER_PAYLOAD: &str = r#"
import importlib.util
import os
from pathlib import Path
import sys
import time

spec = importlib.util.spec_from_file_location("brain_stop_hook", os.environ["BRAIN_TEST_HOOK"])
hook = importlib.util.module_from_spec(spec)
spec.loader.exec_module(hook)
paused = False

def trace(frame, event, arg):
    global paused
    if not paused and event == "line" and frame.f_code is hook.main.__code__ and "message" in frame.f_locals and frame.f_locals.get("temporary") is None:
        paused = True
        Path(os.environ["BRAIN_TEST_READY"]).touch()
        while not Path(os.environ["BRAIN_TEST_GO"]).exists():
            time.sleep(0.005)
    return trace

sys.settrace(trace)
hook.main()
"#;

    let temporary = tempfile::tempdir().unwrap();
    let response_dir = temporary.path().join("responses");
    let state_db = temporary.path().join("state.db");
    drop(brain::state::Db::open_path(&state_db).unwrap());
    register_session(&state_db, "claude", "session-before-new", "shell-1");

    let ready = temporary.path().join("stop-payload-ready");
    let go = temporary.path().join("continue-stop");
    let mut stop = attributed_command(
        Command::new("python3"),
        &state_db,
        &response_dir,
        "claude",
        "shell-1",
        "job-before-new",
    );
    stop.arg("-c").arg(PAUSE_AFTER_PAYLOAD);
    stop.env("BRAIN_TEST_HOOK", hook_script("agent_session_stop_hook.py"));
    stop.env("BRAIN_TEST_READY", &ready);
    stop.env("BRAIN_TEST_GO", &go);
    let stopped = spawn_hook(
        stop,
        &serde_json::json!({
            "session_id": "session-before-new",
            "last_assistant_message": "stale response"
        }),
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        ready.exists(),
        "Stop hook never reached the payload barrier"
    );

    let start = attributed_hook_command(
        "agent_session_start_hook.py",
        &state_db,
        &response_dir,
        "claude",
        "shell-1",
        "unused",
    );
    let rotated = run_hook(
        start,
        &serde_json::json!({
            "session_id": "session-after-new",
            "source": "startup",
            "hook_event_name": "SessionStart"
        }),
    );
    assert!(rotated.status.success(), "rotation failed: {rotated:?}");

    std::fs::write(&go, b"continue").unwrap();
    let completed = stopped.0.wait_with_output().unwrap();
    assert!(
        completed.status.success(),
        "Stop hook failed: {completed:?}"
    );

    let connection = rusqlite::Connection::open(&state_db).unwrap();
    let before: (Option<i64>, String) = connection
        .query_row(
            "SELECT locked_pid, completion_status FROM brain_sessions
             WHERE agent_session_id = 'session-before-new'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let after: (Option<i64>, String) = connection
        .query_row(
            "SELECT locked_pid, completion_status FROM brain_sessions
             WHERE agent_session_id = 'session-after-new'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(before, (None, "active".to_owned()));
    assert_eq!(after, (Some(42), "active".to_owned()));
    assert!(!response_dir.join("job-before-new.json").exists());
}

#[test]
fn artifact_publication_failure_never_commits_completion_or_leaves_a_staged_file() {
    for agent_kind in ["claude", "codex", "pi"] {
        let temporary = tempfile::tempdir().unwrap();
        let response_dir = temporary.path().join("responses");
        let state_db = temporary.path().join("state.db");
        drop(brain::state::Db::open_path(&state_db).unwrap());
        let session_id = format!("{agent_kind}-publication-failure");
        let instance = format!("{agent_kind}-shell");
        register_session(&state_db, agent_kind, &session_id, &instance);
        std::fs::create_dir_all(response_dir.join("job-failure.json")).unwrap();

        let command = attributed_hook_command(
            "agent_session_stop_hook.py",
            &state_db,
            &response_dir,
            agent_kind,
            &instance,
            "job-failure",
        );
        let output = run_hook(
            command,
            &serde_json::json!({
                "session_id": session_id,
                "last_assistant_message": "must not complete"
            }),
        );

        assert!(output.status.success(), "hook leaked failure: {output:?}");
        assert_eq!(completion_status(&state_db, &session_id), "active");
        let entries = std::fs::read_dir(&response_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(entries, [std::ffi::OsString::from("job-failure.json")]);
    }
}
