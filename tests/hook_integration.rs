//! Integration tests for `scripts/agent_session_start_hook.py`.
//!
//! We exercise the real Python script with a controlled env and stdin (the
//! hook input JSON claude would send) against a temp sqlite DB created by the
//! real `Db::open` migration. The assertion is on the `brain_sessions` state
//! after the hook exits — did it record the session locked to the right
//! instance/pid, free a prior session on `/new`, and correctly no-op when
//! attribution metadata is missing?

mod owned {
    use brain::ownership::schema::Record;
    include!("support/ownership_grant.rs");
}

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use brain::state::Db;
use rusqlite::{Connection, OptionalExtension};

#[path = "hook_integration/atomic.rs"]
mod atomic;
#[path = "hook_integration/contracts.rs"]
mod contracts;
#[path = "hook_integration/grant.rs"]
mod grant;
#[path = "hook_integration/installer.rs"]
mod installer;
#[path = "hook_integration/receiver_lifecycle.rs"]
mod receiver_lifecycle;
#[path = "hook_integration/start_transaction.rs"]
mod start_transaction;

/// Locate the hook script relative to the Cargo manifest.
fn hook_script() -> PathBuf {
    let manifest = env!("CARGO_MANIFEST_DIR");
    PathBuf::from(manifest)
        .join("scripts")
        .join("agent_session_start_hook.py")
}

/// Fresh temp DB with the real schema (via `Db::open`).
fn fresh_db() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let db_path = tmp.path().join("state.db");
    drop(Db::open_path(&db_path).expect("open"));
    (tmp, db_path)
}

fn register_session(
    db_path: &Path,
    agent_kind: &str,
    actor_id: &str,
    session_id: &str,
    instance: &str,
    pid: i32,
) {
    let connection = Connection::open(db_path).unwrap();
    connection
        .execute(
            "INSERT INTO brain_sessions
               (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
                workspace_id, actor_id, channel, created_at, last_active_at)
             VALUES (?1, ?2, ?3, ?4, 'test-launch',
                     '11111111-1111-4111-8111-111111111111', ?5, 'interactive', 1, 1)",
            rusqlite::params![agent_kind, session_id, instance, pid, actor_id],
        )
        .unwrap();
}

fn register_manual_session(
    db_path: &Path,
    agent_kind: &str,
    manual_id: &str,
    native_id: &str,
    title: &str,
    position: i64,
) {
    register_session(db_path, agent_kind, "pablo", native_id, manual_id, 4242);
    Connection::open(db_path)
        .unwrap()
        .execute(
            "INSERT INTO manual_sessions
               (manual_session_id, agent_kind, agent_session_id, workspace_id,
                actor_id, channel, title, position, role)
             VALUES (?1, ?2, ?3, '11111111-1111-4111-8111-111111111111',
                     'pablo', 'interactive', ?4, ?5, 'additional')",
            rusqlite::params![manual_id, agent_kind, native_id, title, position],
        )
        .unwrap();
}

fn read_manual_native_id(db_path: &Path, agent_kind: &str, manual_id: &str) -> Option<String> {
    Connection::open(db_path)
        .unwrap()
        .query_row(
            "SELECT agent_session_id FROM manual_sessions
             WHERE manual_session_id = ?1 AND agent_kind = ?2
               AND workspace_id = '11111111-1111-4111-8111-111111111111'
               AND actor_id = 'pablo' AND channel = 'interactive'",
            rusqlite::params![manual_id, agent_kind],
            |row| row.get(0),
        )
        .optional()
        .unwrap()
}

/// Run the hook with the given attribution env (None → ambient, no env set)
/// and stdin payload.
fn run_hook(db_path: &Path, attribution: Option<(&str, i32)>, input: &str) -> std::process::Output {
    let mut cmd = Command::new("python3");
    cmd.arg(hook_script());
    for name in [
        "BRAIN_WORKSPACE_ID",
        "BRAIN_WORKSPACE",
        "BRAIN_ROOT",
        "BRAIN_ACTOR_ID",
        "BRAIN_CHANNEL",
        "BRAIN_AGENT_KIND",
        "BRAIN_INSTANCE_ID",
        "BRAIN_PID",
        "BRAIN_STATE_DB",
    ] {
        cmd.env_remove(name);
    }
    cmd.env("BRAIN_STATE_DB", db_path);
    if let Some((instance, pid)) = attribution {
        cmd.env("BRAIN_WORKSPACE_ID", "11111111-1111-4111-8111-111111111111");
        cmd.env("BRAIN_WORKSPACE", "family");
        cmd.env("BRAIN_ROOT", "/tmp/family");
        cmd.env("BRAIN_ACTOR_ID", "pablo");
        cmd.env("BRAIN_CHANNEL", "interactive");
        cmd.env("BRAIN_AGENT_KIND", "claude");
        cmd.env("BRAIN_INSTANCE_ID", instance);
        cmd.env("BRAIN_PID", pid.to_string());
    }
    run_hook_command(cmd, input)
}

fn run_scoped_hook(
    db_path: &Path,
    agent_kind: &str,
    actor_id: &str,
    instance: &str,
    input: &str,
) -> std::process::Output {
    run_hook_command(
        scoped_hook_command(db_path, agent_kind, actor_id, instance),
        input,
    )
}

fn scoped_hook_command(
    db_path: &Path,
    agent_kind: &str,
    actor_id: &str,
    instance: &str,
) -> Command {
    let mut cmd = Command::new("python3");
    cmd.arg(hook_script());
    cmd.env("BRAIN_WORKSPACE_ID", "11111111-1111-4111-8111-111111111111");
    cmd.env("BRAIN_WORKSPACE", "family");
    cmd.env("BRAIN_ROOT", "/tmp/family");
    cmd.env("BRAIN_ACTOR_ID", actor_id);
    cmd.env("BRAIN_CHANNEL", "interactive");
    cmd.env("BRAIN_AGENT_KIND", agent_kind);
    cmd.env("BRAIN_INSTANCE_ID", instance);
    cmd.env("BRAIN_PID", "4242");
    cmd.env("BRAIN_STATE_DB", db_path);
    cmd
}

struct TestGrantGuard {
    _dir: tempfile::TempDir,
    _lock: std::fs::File,
}

#[cfg(unix)]
fn attach_live_test_grant(cmd: &mut Command) -> Option<TestGrantGuard> {
    use fs2::FileExt as _;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let mut env_map = std::collections::HashMap::<String, String>::new();
    for (k, v) in cmd.get_envs() {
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
        .unwrap_or(4242);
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
    let nonce = "test-hook-integration-nonce";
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
    cmd.env("BRAIN_LIFECYCLE_DIR", &lifecycle);
    cmd.env("BRAIN_LAUNCH_NONCE", nonce);
    Some(TestGrantGuard {
        _dir: dir,
        _lock: lock,
    })
}

fn spawn_hook_command(mut cmd: Command, input: &str) -> (Child, Option<TestGrantGuard>) {
    #[cfg(unix)]
    let guard = attach_live_test_grant(&mut cmd);
    #[cfg(not(unix))]
    let guard = None;
    cmd.stdin(Stdio::piped());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn python3");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    drop(child.stdin.take());
    (child, guard)
}

fn run_hook_command(cmd: Command, input: &str) -> std::process::Output {
    let (child, _guard) = spawn_hook_command(cmd, input);
    child.wait_with_output().expect("wait hook")
}

fn attributed_hook_command(
    db_path: &Path,
    agent_kind: &str,
    actor_id: &str,
    instance: &str,
    pid: i32,
) -> Command {
    let mut cmd = Command::new("python3");
    cmd.env("BRAIN_WORKSPACE_ID", "11111111-1111-4111-8111-111111111111");
    cmd.env("BRAIN_WORKSPACE", "family");
    cmd.env("BRAIN_ROOT", "/tmp/family");
    cmd.env("BRAIN_ACTOR_ID", actor_id);
    cmd.env("BRAIN_CHANNEL", "interactive");
    cmd.env("BRAIN_AGENT_KIND", agent_kind);
    cmd.env("BRAIN_INSTANCE_ID", instance);
    cmd.env("BRAIN_PID", pid.to_string());
    cmd.env("BRAIN_STATE_DB", db_path);
    cmd
}

/// Read immutable attribution plus lock state for a session row.
fn read_session(
    db_path: &Path,
    session_id: &str,
) -> Option<(String, Option<i64>, String, String, String, String)> {
    let conn = Connection::open(db_path).unwrap();
    conn.query_row(
        "SELECT brain_instance_id, locked_pid, agent_kind, workspace_id, actor_id, channel
         FROM brain_sessions WHERE agent_session_id = ?1",
        [session_id],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        },
    )
    .ok()
}

/// The SessionStart payload a *forked* session sends. Background agents fork
/// the panel's conversation and inherit its `BRAIN_*` environment, so this is
/// what reaches the hook when one starts.
fn fork_input(session_id: &str) -> String {
    serde_json::json!({
        "session_id": session_id,
        "source": "fork",
        "hook_event_name": "SessionStart",
    })
    .to_string()
}

fn start_input(session_id: &str) -> String {
    serde_json::json!({
        "session_id": session_id,
        "source": "startup",
        "hook_event_name": "SessionStart",
    })
    .to_string()
}

#[path = "hook_integration/lifecycle.rs"]
mod lifecycle;
