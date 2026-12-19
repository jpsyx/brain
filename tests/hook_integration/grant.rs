//! Integration tests for revocable per-launch `grant.json` enforcement inside
//! `scripts/agent_session_start_hook.py` and `scripts/agent_session_stop_hook.py`.

use std::io::Write as _;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rusqlite::Connection;

use super::{fresh_db, hook_script};

fn stop_hook_script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join("agent_session_stop_hook.py")
}

fn write_grant(dir: &Path, doc: &serde_json::Value, mode: u32) -> PathBuf {
    let path = dir.join("grant.json");
    std::fs::write(&path, serde_json::to_vec(doc).unwrap()).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path
}

fn run_py(script: &Path, stdin_json: &str, envs: &[(&str, String)]) {
    let mut cmd = Command::new("python3");
    cmd.arg(script)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/opt/homebrew/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("spawn hook");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin_json.as_bytes())
        .unwrap();
    let status = child.wait().expect("wait hook");
    assert!(status.success(), "hook must exit 0 silently");
}

#[test]
fn valid_live_grant_allows_start_and_stop_while_revoked_symlink_and_mismatch_fail_closed() {
    let (tmp, db_path) = fresh_db();
    let ws_root = tmp.path().join("ws");
    let lifecycle_dir = tmp.path().join("bundle/lifecycle");
    let resp_dir = tmp.path().join("responses");
    std::fs::create_dir_all(&ws_root).unwrap();
    std::fs::create_dir_all(&lifecycle_dir).unwrap();
    std::fs::create_dir_all(&resp_dir).unwrap();
    std::fs::set_permissions(&lifecycle_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

    let ws_id = "11111111-1111-4111-8111-111111111111";
    let conn = Connection::open(&db_path).unwrap();
    // Seed an active lineage for instance "inst-1" in ws_id AND a separate workspace
    // sharing the same instance id (must NEVER be unlocked by ws_id's start hook).
    conn.execute(
        "INSERT INTO brain_sessions
           (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
            workspace_id, actor_id, channel, created_at, last_active_at, completion_status)
         VALUES ('claude', 'seed-1', 'inst-1', 4242, 'fresh', ?1, 'pablo', 'interactive', 1, 1, 'active')",
        [ws_id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO brain_sessions
           (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
            workspace_id, actor_id, channel, created_at, last_active_at, completion_status)
         VALUES ('claude', 'other-ws-1', 'inst-1', 7777, 'fresh', '22222222-2222-4222-8222-222222222222', 'pablo', 'interactive', 1, 1, 'active')",
        [],
    )
    .unwrap();

    let base_envs = vec![
        ("HOME", tmp.path().display().to_string()),
        ("BRAIN_WORKSPACE_ID", ws_id.to_owned()),
        ("BRAIN_WORKSPACE", "personal".to_owned()),
        ("BRAIN_ROOT", ws_root.display().to_string()),
        ("BRAIN_ACTOR_ID", "pablo".to_owned()),
        ("BRAIN_CHANNEL", "interactive".to_owned()),
        ("BRAIN_AGENT_KIND", "claude".to_owned()),
        ("BRAIN_INSTANCE_ID", "inst-1".to_owned()),
        ("BRAIN_PID", "4242".to_owned()),
        ("BRAIN_STATE_DB", db_path.display().to_string()),
        ("BRAIN_RESPONSE_DIR", resp_dir.display().to_string()),
        ("BRAIN_RESPONSE_ID", "resp-1".to_owned()),
        ("BRAIN_LIFECYCLE_DIR", lifecycle_dir.display().to_string()),
        ("BRAIN_REQUIRE_GRANT", "1".to_owned()),
    ];

    // 1. Missing (revoked) grant -> start hook is a total no-op (no DB mutation, no ready marker).
    run_py(
        &hook_script(),
        r#"{"session_id":"rotated-revoked","source":"startup"}"#,
        &base_envs,
    );
    assert!(!lifecycle_dir.join("ready").exists());
    let rotated_exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM brain_sessions WHERE agent_session_id = 'rotated-revoked'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rotated_exists, 0);

    // 2. Wrong permissions (0644) -> rejected.
    let valid_doc = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": "nonce-1",
        "workspace_id": ws_id,
        "actor_id": "pablo",
        "channel": "interactive",
        "frontend": "claude",
        "instance_id": "inst-1",
        "pid": 4242,
        "response_id": "resp-1"
    });
    let grant_path = write_grant(&lifecycle_dir, &valid_doc, 0o644);
    run_py(
        &hook_script(),
        r#"{"session_id":"rotated-bad-mode","source":"startup"}"#,
        &base_envs,
    );
    assert!(!lifecycle_dir.join("ready").exists());
    std::fs::remove_file(&grant_path).unwrap();

    // 3. Symlinked grant.json -> rejected.
    let outside = tmp.path().join("outside-grant.json");
    std::fs::write(&outside, serde_json::to_vec(&valid_doc).unwrap()).unwrap();
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o600)).unwrap();
    symlink(&outside, &grant_path).unwrap();
    run_py(
        &hook_script(),
        r#"{"session_id":"rotated-symlink","source":"startup"}"#,
        &base_envs,
    );
    assert!(!lifecycle_dir.join("ready").exists());
    std::fs::remove_file(&grant_path).unwrap();

    // 4. Valid 0600 grant -> start hook records rotation, writes ready, and leaves
    //    the unrelated workspace row locked!
    write_grant(&lifecycle_dir, &valid_doc, 0o600);
    run_py(
        &hook_script(),
        r#"{"session_id":"rotated-ok","source":"startup"}"#,
        &base_envs,
    );
    assert!(lifecycle_dir.join("ready").is_file());
    let other_ws_pid: Option<i64> = conn
        .query_row(
            "SELECT locked_pid FROM brain_sessions WHERE agent_session_id = 'other-ws-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        other_ws_pid,
        Some(7777),
        "start hook must never unlock an unrelated workspace sharing brain_instance_id"
    );

    // 5. Revoke grant before stop -> stop hook rolls back with zero response file and active status.
    std::fs::remove_file(&grant_path).unwrap();
    run_py(
        &stop_hook_script(),
        r#"{"session_id":"rotated-ok","last_assistant_message":"revoked reply"}"#,
        &base_envs,
    );
    assert!(!resp_dir.join("resp-1.json").exists());
    let status_after_revoked: String = conn
        .query_row(
            "SELECT completion_status FROM brain_sessions WHERE agent_session_id = 'rotated-ok'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(status_after_revoked, "active");

    // 6. Restore valid 0600 grant -> stop hook publishes response and marks completed.
    write_grant(&lifecycle_dir, &valid_doc, 0o600);
    run_py(
        &stop_hook_script(),
        r#"{"session_id":"rotated-ok","last_assistant_message":"authorized reply"}"#,
        &base_envs,
    );
    assert!(resp_dir.join("resp-1.json").is_file());
    let status_after_valid: String = conn
        .query_row(
            "SELECT completion_status FROM brain_sessions WHERE agent_session_id = 'rotated-ok'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(status_after_valid, "completed");
}
