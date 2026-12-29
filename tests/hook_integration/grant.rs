//! Task 9 + D54 (M2-F8): Revocable per-launch grant enforcement, paused-bridge
//! serialization races (both orders), FIFO non-blocking refusal, unlocked-start
//! refusal, omitted-PID refusal, untracked skill grant, and delegated
//! observation bridge grant enforcement.

use std::{
    fs,
    io::Write as _,
    os::unix::fs::{MetadataExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use fs2::FileExt as _;
use rusqlite::Connection;
use tempfile::TempDir;

const WORKSPACE_ID: &str = "11111111-2222-4333-8444-555555555555";
const ACTOR_ID: &str = "pablo";
const INSTANCE_ID: &str = "manual-1";

fn start_hook_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/agent_session_start_hook.py")
}

fn stop_hook_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/agent_session_stop_hook.py")
}

fn observation_bridge_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/receiver_observation_bridge.py")
}

fn setup_db(db_path: &Path, session_id: &str, locked_pid: Option<u32>, channel: &str) {
    let conn = Connection::open(db_path).expect("open db");
    conn.execute_batch(
        "CREATE TABLE brain_sessions (
            agent_kind TEXT NOT NULL,
            agent_session_id TEXT NOT NULL,
            brain_instance_id TEXT,
            locked_pid INTEGER,
            source TEXT,
            workspace_id TEXT NOT NULL,
            actor_id TEXT NOT NULL,
            channel TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            last_active_at INTEGER NOT NULL,
            completion_status TEXT NOT NULL DEFAULT 'active',
            PRIMARY KEY (agent_kind, agent_session_id, workspace_id, actor_id, channel)
        );
        CREATE TABLE manual_sessions (
            manual_session_id TEXT PRIMARY KEY,
            agent_kind TEXT NOT NULL,
            agent_session_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            actor_id TEXT NOT NULL,
            channel TEXT NOT NULL
        );
        CREATE TABLE receiver_session_registrations (
            workspace_id TEXT NOT NULL,
            agent_kind TEXT NOT NULL,
            actor_id TEXT NOT NULL,
            channel TEXT NOT NULL,
            brain_instance_id TEXT NOT NULL
        );",
    )
    .expect("create schema");
    conn.execute(
        "INSERT INTO brain_sessions
         (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
          workspace_id, actor_id, channel, created_at, last_active_at, completion_status)
         VALUES ('claude', ?, ?, ?, 'startup', ?, ?, ?, 1, 1, 'active')",
        rusqlite::params![session_id, INSTANCE_ID, locked_pid, WORKSPACE_ID, ACTOR_ID, channel],
    )
    .expect("seed brain_sessions");
    conn.execute(
        "INSERT INTO manual_sessions
         (manual_session_id, agent_kind, agent_session_id, workspace_id, actor_id, channel)
         VALUES (?, 'claude', ?, ?, ?, ?)",
        rusqlite::params![INSTANCE_ID, session_id, WORKSPACE_ID, ACTOR_ID, channel],
    )
    .expect("seed manual_sessions");
}

fn create_bundle_with_owner_lock(root: &Path) -> (PathBuf, String, fs::File) {
    let lifecycle_dir = root.join("lifecycle");
    fs::create_dir_all(&lifecycle_dir).expect("mkdir lifecycle");
    let owner_lock = root.join("owner.lock");
    let lock_file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&owner_lock)
        .expect("open owner.lock");
    fs::set_permissions(&owner_lock, fs::Permissions::from_mode(0o600)).expect("chmod owner.lock");
    lock_file.try_lock_exclusive().expect("lock owner.lock");
    let meta = lock_file.metadata().expect("stat owner.lock");
    let owner_lock_id = format!("{}:{}", meta.dev(), meta.ino());
    (lifecycle_dir, owner_lock_id, lock_file)
}

fn write_grant(lifecycle_dir: &Path, grant: &serde_json::Value) {
    let mut grant = grant.clone();
    super::owned::own_grant(lifecycle_dir, &mut grant);
    let path = lifecycle_dir.join("grant.json");
    let _ = fs::remove_file(&path);
    fs::write(&path, serde_json::to_vec(&grant).unwrap()).expect("write grant");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("chmod grant");
}

fn run_hook(script: &Path, envs: &[(&str, &str)], stdin_json: &str) {
    let mut cmd = Command::new("python3");
    cmd.arg(script)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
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
        .expect("write stdin");
    let status = child.wait().expect("wait hook");
    assert!(status.success(), "hook must exit 0");
}

#[test]
fn valid_live_grant_allows_start_and_stop_while_revoked_symlink_fifo_unlocked_and_mismatch_fail_closed()
{
    let temp = TempDir::new().expect("tempdir");
    let db_path = temp.path().join("state.db");
    let resp_dir = temp.path().join("responses");
    fs::create_dir_all(&resp_dir).expect("mkdir responses");
    let (lifecycle_dir, owner_lock_id, _owner_lock) =
        create_bundle_with_owner_lock(&temp.path().join("bundle"));

    let pid = 4242_u32;
    let pid_str = pid.to_string();
    let nonce = "nonce-live-1";
    setup_db(&db_path, "sess-1", Some(pid), "interactive");

    let valid_grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": nonce,
        "generation": 1,
        "role": "manual",
        "workspace_id": WORKSPACE_ID,
        "actor_id": ACTOR_ID,
        "channel": "interactive",
        "frontend": "claude",
        "owner_lock_id": owner_lock_id,
        "instance_id": INSTANCE_ID,
        "pid": pid,
        "response_id": "resp-1"
    });

    let base_env: Vec<(&str, String)> = vec![
        ("BRAIN_WORKSPACE_ID", WORKSPACE_ID.to_owned()),
        ("BRAIN_WORKSPACE", "personal".to_owned()),
        ("BRAIN_ROOT", temp.path().display().to_string()),
        ("BRAIN_ACTOR_ID", ACTOR_ID.to_owned()),
        ("BRAIN_CHANNEL", "interactive".to_owned()),
        ("BRAIN_AGENT_KIND", "claude".to_owned()),
        ("BRAIN_INSTANCE_ID", INSTANCE_ID.to_owned()),
        ("BRAIN_PID", pid_str),
        ("BRAIN_STATE_DB", db_path.display().to_string()),
        ("BRAIN_RESPONSE_DIR", resp_dir.display().to_string()),
        ("BRAIN_RESPONSE_ID", "resp-1".to_owned()),
        ("BRAIN_LIFECYCLE_DIR", lifecycle_dir.display().to_string()),
        ("BRAIN_LAUNCH_NONCE", nonce.to_owned()),
    ];
    let env_refs = |extra: &[(&'static str, &'static str)]| -> Vec<(&str, &str)> {
        let mut out: Vec<(&str, &str)> = base_env
            .iter()
            .map(|(k, v)| (*k, v.as_str()))
            .collect();
        for (k, v) in extra {
            out.retain(|(ek, _)| ek != k);
            out.push((*k, *v));
        }
        out
    };

    // 1. Missing (revoked) grant fails closed even with ambient BRAIN_REQUIRE_GRANT=0.
    run_hook(
        &start_hook_path(),
        &env_refs(&[("BRAIN_REQUIRE_GRANT", "0")]),
        r#"{"session_id":"sess-revoked","source":"startup"}"#,
    );
    assert!(
        !lifecycle_dir.join("ready").exists(),
        "revoked grant must not publish ready"
    );

    // 2. Wrong nonce fails closed.
    write_grant(&lifecycle_dir, &valid_grant);
    run_hook(
        &start_hook_path(),
        &env_refs(&[("BRAIN_LAUNCH_NONCE", "wrong-nonce")]),
        r#"{"session_id":"sess-wrong-nonce","source":"startup"}"#,
    );
    assert!(
        !lifecycle_dir.join("ready").exists(),
        "wrong launch_nonce must fail closed"
    );

    // 3. Omitted PID fails closed for managed grant.
    let no_pid_env: Vec<(&str, &str)> = base_env
        .iter()
        .filter(|(k, _)| *k != "BRAIN_PID")
        .map(|(k, v)| (*k, v.as_str()))
        .collect();
    run_hook(
        &start_hook_path(),
        &no_pid_env,
        r#"{"session_id":"sess-no-pid","source":"startup"}"#,
    );
    assert!(
        !lifecycle_dir.join("ready").exists(),
        "omitted BRAIN_PID must fail closed for managed grant"
    );

    // 4. Symlinked grant fails closed.
    let external = temp.path().join("external-grant.json");
    fs::write(&external, serde_json::to_vec(&valid_grant).unwrap()).unwrap();
    fs::set_permissions(&external, fs::Permissions::from_mode(0o600)).unwrap();
    fs::remove_file(lifecycle_dir.join("grant.json")).unwrap();
    std::os::unix::fs::symlink(&external, lifecycle_dir.join("grant.json")).unwrap();
    run_hook(
        &start_hook_path(),
        &env_refs(&[]),
        r#"{"session_id":"sess-symlink","source":"startup"}"#,
    );
    assert!(
        !lifecycle_dir.join("ready").exists(),
        "symlinked grant must fail closed"
    );
    fs::remove_file(lifecycle_dir.join("grant.json")).unwrap();

    // 5. Blocking FIFO grant fails closed immediately without hanging (O_NONBLOCK).
    let fifo_path = lifecycle_dir.join("grant.json");
    nix::unistd::mkfifo(&fifo_path, nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR)
        .expect("mkfifo grant.json");
    let started = Instant::now();
    run_hook(
        &start_hook_path(),
        &env_refs(&[]),
        r#"{"session_id":"sess-fifo","source":"startup"}"#,
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "FIFO grant must fail closed immediately via O_NONBLOCK"
    );
    assert!(!lifecycle_dir.join("ready").exists());
    fs::remove_file(&fifo_path).unwrap();

    // 6. Unlocked exact start (locked_pid IS NULL) fails closed under a managed grant.
    write_grant(&lifecycle_dir, &valid_grant);
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute(
            "UPDATE brain_sessions SET locked_pid = NULL WHERE agent_session_id = 'sess-1'",
            [],
        )
        .unwrap();
    }
    run_hook(
        &start_hook_path(),
        &env_refs(&[]),
        r#"{"session_id":"sess-1","source":"startup"}"#,
    );
    assert!(
        !lifecycle_dir.join("ready").exists(),
        "unlocked exact start must fail closed under managed grant"
    );
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute(
            "UPDATE brain_sessions SET locked_pid = ? WHERE agent_session_id = 'sess-1'",
            [pid],
        )
        .unwrap();
    }

    // 7. Valid live grant allows Start + ready marker inside BEGIN IMMEDIATE.
    run_hook(
        &start_hook_path(),
        &env_refs(&[]),
        r#"{"session_id":"sess-2","source":"clear"}"#,
    );
    assert!(
        lifecycle_dir.join("ready").is_file(),
        "valid grant must publish ready"
    );

    // 8. Revoking grant blocks Stop publication.
    fs::remove_file(lifecycle_dir.join("grant.json")).unwrap();
    run_hook(
        &stop_hook_path(),
        &env_refs(&[]),
        r#"{"session_id":"sess-2","last_assistant_message":"late reply"}"#,
    );
    assert!(
        !resp_dir.join("resp-1.json").exists(),
        "revoked grant must block Stop publication"
    );

    // 9. Restoring valid grant allows Stop publication.
    write_grant(&lifecycle_dir, &valid_grant);
    run_hook(
        &stop_hook_path(),
        &env_refs(&[]),
        r#"{"session_id":"sess-2","last_assistant_message":"authorized reply"}"#,
    );
    assert!(
        resp_dir.join("resp-1.json").is_file(),
        "valid grant must allow Stop publication"
    );
}

#[test]
fn paused_start_and_stop_bridges_serialize_against_retirement_and_same_pid_reopen() {
    let temp = TempDir::new().expect("tempdir");
    let db_path = temp.path().join("state.db");
    let resp_dir = temp.path().join("responses");
    fs::create_dir_all(&resp_dir).expect("mkdir responses");
    let (lifecycle_dir, owner_lock_id, _owner_lock) =
        create_bundle_with_owner_lock(&temp.path().join("bundle"));

    let pid = 7777_u32;
    let pid_str = pid.to_string();
    setup_db(&db_path, "sess-old", Some(pid), "interactive");

    let old_grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": "nonce-old",
        "generation": 1,
        "role": "manual",
        "workspace_id": WORKSPACE_ID,
        "actor_id": ACTOR_ID,
        "channel": "interactive",
        "frontend": "claude",
        "owner_lock_id": owner_lock_id,
        "instance_id": INSTANCE_ID,
        "pid": pid,
        "response_id": "resp-old"
    });
    write_grant(&lifecycle_dir, &old_grant);

    // Order A: Hold SQLite BEGIN IMMEDIATE so the spawned Start bridge reaches
    // a deterministic FIFO barrier right before acquiring BEGIN IMMEDIATE;
    // revoke old grant + reopen with same PID on sess-reopened, then commit.
    let writer = Connection::open(&db_path).expect("open writer");
    writer.execute_batch("BEGIN IMMEDIATE").expect("lock db");

    let start_entered = temp.path().join("start-entered.fifo");
    assert!(
        Command::new("mkfifo")
            .arg(&start_entered)
            .status()
            .expect("mkfifo")
            .success()
    );
    let enter_wrapper = r#"
import importlib.util, os
spec = importlib.util.spec_from_file_location("hook", os.environ["BRAIN_TEST_HOOK"])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
with open(os.environ["BRAIN_TEST_ENTERED"], "w") as f:
    f.write("entered")
mod.main()
"#;
    let mut paused_start = Command::new("python3")
        .args(["-c", enter_wrapper])
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .env("BRAIN_TEST_HOOK", start_hook_path())
        .env("BRAIN_TEST_ENTERED", &start_entered)
        .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
        .env("BRAIN_WORKSPACE", "personal")
        .env("BRAIN_ROOT", temp.path())
        .env("BRAIN_ACTOR_ID", ACTOR_ID)
        .env("BRAIN_CHANNEL", "interactive")
        .env("BRAIN_AGENT_KIND", "claude")
        .env("BRAIN_INSTANCE_ID", INSTANCE_ID)
        .env("BRAIN_PID", &pid_str)
        .env("BRAIN_STATE_DB", &db_path)
        .env("BRAIN_LIFECYCLE_DIR", &lifecycle_dir)
        .env("BRAIN_LAUNCH_NONCE", "nonce-old")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn paused start");
    paused_start
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"session_id":"sess-stale-late","source":"clear"}"#)
        .unwrap();
    assert_eq!(fs::read_to_string(&start_entered).unwrap(), "entered");

    // Retire old grant and reopen the same PID on a new session while holding BEGIN IMMEDIATE.
    fs::remove_file(lifecycle_dir.join("grant.json")).unwrap();
    writer
        .execute(
            "UPDATE manual_sessions SET agent_session_id = 'sess-reopened' WHERE manual_session_id = ?",
            [INSTANCE_ID],
        )
        .unwrap();
    writer.execute_batch("COMMIT").expect("release writer lock");

    let status = paused_start.wait().expect("wait paused start");
    assert!(status.success());
    assert!(
        !lifecycle_dir.join("ready").exists(),
        "paused old Start must not publish ready after retirement"
    );
    let current_mapping: String = writer
        .query_row(
            "SELECT agent_session_id FROM manual_sessions WHERE manual_session_id = ?",
            [INSTANCE_ID],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        current_mapping, "sess-reopened",
        "paused old Start must not overwrite reopened same-PID manual mapping"
    );

    // Order A (Stop): deterministic FIFO barrier before BEGIN IMMEDIATE.
    write_grant(&lifecycle_dir, &old_grant);
    writer.execute_batch("BEGIN IMMEDIATE").expect("lock db");
    let stop_entered = temp.path().join("stop-entered.fifo");
    assert!(
        Command::new("mkfifo")
            .arg(&stop_entered)
            .status()
            .expect("mkfifo")
            .success()
    );
    let mut paused_stop = Command::new("python3")
        .args(["-c", enter_wrapper])
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .env("BRAIN_TEST_HOOK", stop_hook_path())
        .env("BRAIN_TEST_ENTERED", &stop_entered)
        .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
        .env("BRAIN_WORKSPACE", "personal")
        .env("BRAIN_ROOT", temp.path())
        .env("BRAIN_ACTOR_ID", ACTOR_ID)
        .env("BRAIN_CHANNEL", "interactive")
        .env("BRAIN_AGENT_KIND", "claude")
        .env("BRAIN_INSTANCE_ID", INSTANCE_ID)
        .env("BRAIN_PID", &pid_str)
        .env("BRAIN_STATE_DB", &db_path)
        .env("BRAIN_RESPONSE_DIR", &resp_dir)
        .env("BRAIN_RESPONSE_ID", "resp-old")
        .env("BRAIN_LIFECYCLE_DIR", &lifecycle_dir)
        .env("BRAIN_LAUNCH_NONCE", "nonce-old")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn paused stop");
    paused_stop
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"session_id":"sess-old","last_assistant_message":"stale reply"}"#)
        .unwrap();
    assert_eq!(fs::read_to_string(&stop_entered).unwrap(), "entered");

    fs::remove_file(lifecycle_dir.join("grant.json")).unwrap();
    writer.execute_batch("COMMIT").expect("release writer lock");

    let stop_status = paused_stop.wait().expect("wait paused stop");
    assert!(stop_status.success());
    assert!(
        !resp_dir.join("resp-old.json").exists(),
        "paused old Stop must not publish response after retirement"
    );
    let completion: String = writer
        .query_row(
            "SELECT completion_status FROM brain_sessions WHERE agent_session_id = 'sess-old'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        completion, "active",
        "paused old Stop must not mark retired session completed"
    );

    // Order B: Start bridge wins BEGIN IMMEDIATE FIRST and pauses inside its
    // transaction at `_write_ready_marker`; retirement tries BEGIN IMMEDIATE on
    // a background thread and MUST wait until the bridge finishes and commits.
    let order_b_ready = temp.path().join("order-b-ready.fifo");
    let order_b_go = temp.path().join("order-b-go.fifo");
    for fifo in [&order_b_ready, &order_b_go] {
        assert!(
            Command::new("mkfifo")
                .arg(fifo)
                .status()
                .expect("mkfifo")
                .success()
        );
    }
    // Restore manual_sessions to the live locked `sess-old` row before Order B.
    writer
        .execute(
            "UPDATE manual_sessions SET agent_session_id = 'sess-old' WHERE manual_session_id = ?",
            [INSTANCE_ID],
        )
        .unwrap();
    write_grant(&lifecycle_dir, &old_grant);
    let order_b_wrapper = r#"
import importlib.util, os
spec = importlib.util.spec_from_file_location("hook", os.environ["BRAIN_TEST_HOOK"])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
orig_write_ready = mod._write_ready_marker
def paused_write_ready(agent_kind):
    with open(os.environ["BRAIN_TEST_READY"], "w") as f:
        f.write("in-tx")
    with open(os.environ["BRAIN_TEST_GO"], "r") as f:
        f.read()
    return orig_write_ready(agent_kind)
mod._write_ready_marker = paused_write_ready
mod.main()
"#;
    let mut order_b_child = Command::new("python3")
        .args(["-c", order_b_wrapper])
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .env("BRAIN_TEST_HOOK", start_hook_path())
        .env("BRAIN_TEST_READY", &order_b_ready)
        .env("BRAIN_TEST_GO", &order_b_go)
        .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
        .env("BRAIN_WORKSPACE", "personal")
        .env("BRAIN_ROOT", temp.path())
        .env("BRAIN_ACTOR_ID", ACTOR_ID)
        .env("BRAIN_CHANNEL", "interactive")
        .env("BRAIN_AGENT_KIND", "claude")
        .env("BRAIN_INSTANCE_ID", INSTANCE_ID)
        .env("BRAIN_PID", &pid_str)
        .env("BRAIN_STATE_DB", &db_path)
        .env("BRAIN_LIFECYCLE_DIR", &lifecycle_dir)
        .env("BRAIN_LAUNCH_NONCE", "nonce-old")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn order-b start");
    order_b_child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"session_id":"sess-order-b-winner","source":"clear"}"#)
        .unwrap();
    // Wait until the bridge is inside BEGIN IMMEDIATE right before ready publication.
    assert_eq!(fs::read_to_string(&order_b_ready).unwrap(), "in-tx");

    // Start retirement on a second thread: it must serialize behind the bridge's BEGIN IMMEDIATE.
    let retire_db = db_path.clone();
    let retire_lifecycle = lifecycle_dir.clone();
    let retire_handle = std::thread::spawn(move || {
        let conn = Connection::open(&retire_db).expect("open retire conn");
        conn.busy_timeout(Duration::from_secs(5)).unwrap();
        conn.execute_batch("BEGIN IMMEDIATE").expect("retire lock");
        let observed_mapping: String = conn
            .query_row(
                "SELECT agent_session_id FROM manual_sessions WHERE manual_session_id = ?",
                [INSTANCE_ID],
                |row| row.get(0),
            )
            .unwrap();
        let _ = fs::remove_file(retire_lifecycle.join("grant.json"));
        conn.execute_batch("COMMIT").expect("retire commit");
        observed_mapping
    });
    // Release the bridge so it finishes writing ready and commits.
    fs::write(&order_b_go, "go").unwrap();
    assert!(order_b_child.wait().unwrap().success());
    let observed_after_wait = retire_handle.join().unwrap();
    assert_eq!(
        observed_after_wait, "sess-order-b-winner",
        "Order B retirement must wait for the in-flight bridge transaction and observe its committed state"
    );
    assert!(
        lifecycle_dir.join("ready").is_file(),
        "Order B bridge winner must have published ready before retirement committed"
    );
    assert!(
        !lifecycle_dir.join("grant.json").exists(),
        "Order B retirement must revoke grant.json after observing the committed winner"
    );

    // B3: Stripping both BRAIN_LIFECYCLE_DIR and BRAIN_LAUNCH_NONCE must fail closed
    // (never fall back to unlocked or grantless interactive start/stop).
    let status_no_grant = Command::new("python3")
        .arg(start_hook_path())
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
        .env("BRAIN_WORKSPACE", "personal")
        .env("BRAIN_ROOT", temp.path())
        .env("BRAIN_ACTOR_ID", ACTOR_ID)
        .env("BRAIN_CHANNEL", "interactive")
        .env("BRAIN_AGENT_KIND", "claude")
        .env("BRAIN_INSTANCE_ID", INSTANCE_ID)
        .env("BRAIN_PID", &pid_str)
        .env("BRAIN_STATE_DB", &db_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .and_then(|mut child| {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(br#"{"session_id":"sess-bypass-attempt","source":"clear"}"#)?;
            child.wait()
        })
        .expect("run no-grant start");
    assert!(status_no_grant.success());
    let mapping_after_bypass: String = writer
        .query_row(
            "SELECT agent_session_id FROM manual_sessions WHERE manual_session_id = ?",
            [INSTANCE_ID],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        mapping_after_bypass, "sess-order-b-winner",
        "stripping both BRAIN_LIFECYCLE_DIR and BRAIN_LAUNCH_NONCE must fail closed"
    );
}

#[test]
fn untracked_skill_grant_writes_ready_without_db_and_fails_closed_when_revoked() {
    let temp = TempDir::new().expect("tempdir");
    let (lifecycle_dir, owner_lock_id, _owner_lock) =
        create_bundle_with_owner_lock(&temp.path().join("bundle"));

    let skill_grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": "nonce-skill-1",
        "generation": 2,
        "role": "skill",
        "workspace_id": WORKSPACE_ID,
        "actor_id": ACTOR_ID,
        "channel": "interactive",
        "frontend": "claude",
        "owner_lock_id": owner_lock_id,
    });
    let envs = [
        ("BRAIN_WORKSPACE_ID", WORKSPACE_ID),
        ("BRAIN_WORKSPACE", "personal"),
        ("BRAIN_ROOT", temp.path().to_str().unwrap()),
        ("BRAIN_ACTOR_ID", ACTOR_ID),
        ("BRAIN_CHANNEL", "interactive"),
        ("BRAIN_AGENT_KIND", "claude"),
        ("BRAIN_LIFECYCLE_DIR", lifecycle_dir.to_str().unwrap()),
        ("BRAIN_LAUNCH_NONCE", "nonce-skill-1"),
    ];

    // Revoked skill grant does not write ready.
    run_hook(
        &start_hook_path(),
        &envs,
        r#"{"session_id":"skill-1","source":"startup"}"#,
    );
    assert!(!lifecycle_dir.join("ready").exists());

    // Live skill grant writes ready with no BRAIN_STATE_DB / BRAIN_INSTANCE_ID.
    write_grant(&lifecycle_dir, &skill_grant);
    run_hook(
        &start_hook_path(),
        &envs,
        r#"{"session_id":"skill-1","source":"startup"}"#,
    );
    assert!(lifecycle_dir.join("ready").is_file());
}

#[test]
fn receiver_observation_bridge_rejects_revoked_and_mismatched_grant() {
    let temp = TempDir::new().expect("tempdir");
    let (lifecycle_dir, owner_lock_id, _owner_lock) =
        create_bundle_with_owner_lock(&temp.path().join("bundle"));
    let obs_parent = temp.path().canonicalize().unwrap().join("private");
    let obs_dir = obs_parent.join("obs");
    fs::create_dir_all(&obs_dir).expect("mkdir obs");
    fs::set_permissions(&obs_parent, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&obs_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let obs_path = obs_dir.join("job.json");
    let token = "11111111-2222-4333-8444-999999999999";

    let rx_instance = "22222222-3333-4444-8555-666666666666";
    let receiver_grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": "nonce-rx-1",
        "generation": 3,
        "role": "receiver",
        "workspace_id": WORKSPACE_ID,
        "actor_id": ACTOR_ID,
        "channel": "sms",
        "frontend": "claude",
        "owner_lock_id": owner_lock_id,
        "instance_id": rx_instance,
        "pid": 8888,
        "response_id": "resp-rx-1"
    });
    let payload = format!(
        r#"{{"hook_event_name":"UserPromptSubmit","session_id":"sess-rx","prompt":"hi\n<!-- brain:receiver-job-token={token} -->","prompt_id":"turn-1"}}"#
    );
    let db_path = temp.path().join("rx-state.db");
    drop(brain::state::Db::open_path(&db_path).expect("open rx state db"));
    let envs = [
        ("BRAIN_WORKSPACE_ID", WORKSPACE_ID),
        ("BRAIN_WORKSPACE", "personal"),
        ("BRAIN_ROOT", temp.path().to_str().unwrap()),
        ("BRAIN_ACTOR_ID", ACTOR_ID),
        ("BRAIN_CHANNEL", "sms"),
        ("BRAIN_AGENT_KIND", "claude"),
        ("BRAIN_INSTANCE_ID", rx_instance),
        ("BRAIN_PID", "8888"),
        ("BRAIN_STATE_DB", db_path.to_str().unwrap()),
        ("BRAIN_RESPONSE_ID", "resp-rx-1"),
        ("BRAIN_RECEIVER_JOB_TOKEN", token),
        ("BRAIN_RECEIVER_OBSERVATION_PATH", obs_path.to_str().unwrap()),
        ("BRAIN_LIFECYCLE_DIR", lifecycle_dir.to_str().unwrap()),
        ("BRAIN_LAUNCH_NONCE", "nonce-rx-1"),
    ];

    // Missing grant rejected.
    let mut cmd = Command::new("python3");
    cmd.arg(observation_bridge_path())
        .arg("--require-write")
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in &envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("spawn obs bridge");
    child.stdin.take().unwrap().write_all(payload.as_bytes()).unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(!obs_path.exists());

    // Valid grant with missing BRAIN_STATE_DB must fail closed (R2-B3).
    write_grant(&lifecycle_dir, &receiver_grant);
    let mut cmd_no_db = Command::new("python3");
    cmd_no_db
        .arg(observation_bridge_path())
        .arg("--require-write")
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in &envs {
        if *k != "BRAIN_STATE_DB" {
            cmd_no_db.env(k, v);
        }
    }
    let mut child_no_db = cmd_no_db.spawn().expect("spawn obs bridge no db");
    child_no_db
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    assert!(!child_no_db.wait().unwrap().success());
    assert!(!obs_path.exists());

    // Valid grant with BRAIN_STATE_DB accepted.
    let mut cmd2 = Command::new("python3");
    cmd2.arg(observation_bridge_path())
        .arg("--require-write")
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in &envs {
        cmd2.env(k, v);
    }
    let mut child2 = cmd2.spawn().expect("spawn obs bridge 2");
    child2.stdin.take().unwrap().write_all(payload.as_bytes()).unwrap();
    assert!(child2.wait().unwrap().success());
    assert!(obs_path.is_file());
}

#[test]
fn expected_native_id_chains_across_new_rotations_and_rejects_mismatch_and_fork() {
    let temp = TempDir::new().expect("tempdir");
    let db_path = temp.path().join("state.db");
    let (lifecycle_dir, owner_lock_id, _owner_lock) =
        create_bundle_with_owner_lock(&temp.path().join("bundle"));

    let pid = 6161_u32;
    let pid_str = pid.to_string();
    // Fresh Codex starts with placeholder P locked, rotates P -> S1, then /new S1 -> S2.
    setup_db(&db_path, "placeholder-P", Some(pid), "interactive");
    let grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": "nonce-chain-1",
        "generation": 1,
        "role": "manual",
        "workspace_id": WORKSPACE_ID,
        "actor_id": ACTOR_ID,
        "channel": "interactive",
        "frontend": "claude",
        "owner_lock_id": owner_lock_id,
        "instance_id": INSTANCE_ID,
        "pid": pid,
        "expected_native_id": "placeholder-P",
        "response_id": "resp-chain-1"
    });
    write_grant(&lifecycle_dir, &grant);
    let envs = [
        ("BRAIN_WORKSPACE_ID", WORKSPACE_ID),
        ("BRAIN_WORKSPACE", "personal"),
        ("BRAIN_ROOT", temp.path().to_str().unwrap()),
        ("BRAIN_ACTOR_ID", ACTOR_ID),
        ("BRAIN_CHANNEL", "interactive"),
        ("BRAIN_AGENT_KIND", "claude"),
        ("BRAIN_INSTANCE_ID", INSTANCE_ID),
        ("BRAIN_PID", &pid_str),
        ("BRAIN_STATE_DB", db_path.to_str().unwrap()),
        ("BRAIN_LIFECYCLE_DIR", lifecycle_dir.to_str().unwrap()),
        ("BRAIN_LAUNCH_NONCE", "nonce-chain-1"),
    ];

    // 1. Initial bind P -> S1 succeeds and writes 0600 binding-receipt.json.
    run_hook(
        &start_hook_path(),
        &envs,
        r#"{"session_id":"native-S1","source":"startup"}"#,
    );
    let conn = Connection::open(&db_path).expect("open db");
    let mapped_1: String = conn
        .query_row(
            "SELECT agent_session_id FROM manual_sessions WHERE manual_session_id = ?",
            [INSTANCE_ID],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(mapped_1, "native-S1");

    // 2. First /new (S1 -> S2) chains through binding-receipt.json and succeeds.
    run_hook(
        &start_hook_path(),
        &envs,
        r#"{"session_id":"native-S2","source":"clear"}"#,
    );
    let mapped_2: String = conn
        .query_row(
            "SELECT agent_session_id FROM manual_sessions WHERE manual_session_id = ?",
            [INSTANCE_ID],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(mapped_2, "native-S2");

    // 3. Second /new (S2 -> S3) also succeeds via updated binding-receipt.json.
    run_hook(
        &start_hook_path(),
        &envs,
        r#"{"session_id":"native-S3","source":"clear"}"#,
    );
    let mapped_3: String = conn
        .query_row(
            "SELECT agent_session_id FROM manual_sessions WHERE manual_session_id = ?",
            [INSTANCE_ID],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(mapped_3, "native-S3");

    // 4. Fork under a live grant must be rejected without displacing S3.
    run_hook(
        &start_hook_path(),
        &envs,
        r#"{"session_id":"fork-child","source":"fork"}"#,
    );
    let mapped_after_fork: String = conn
        .query_row(
            "SELECT agent_session_id FROM manual_sessions WHERE manual_session_id = ?",
            [INSTANCE_ID],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(mapped_after_fork, "native-S3");

    // 5. Mismatched expected_native_id with no matching receipt must fail closed
    //    EVEN WHEN the incoming payload `session_id` equals the DB's current locked row (`native-S3`, H1).
    let _ = fs::remove_file(lifecycle_dir.join("binding-receipt.json"));
    let _ = fs::remove_file(lifecycle_dir.join("ready"));
    let bad_grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": "nonce-chain-1",
        "generation": 1,
        "role": "manual",
        "workspace_id": WORKSPACE_ID,
        "actor_id": ACTOR_ID,
        "channel": "interactive",
        "frontend": "claude",
        "owner_lock_id": owner_lock_id,
        "instance_id": INSTANCE_ID,
        "pid": pid,
        "expected_native_id": "nonexistent-expected",
        "response_id": "resp-chain-1"
    });
    write_grant(&lifecycle_dir, &bad_grant);
    run_hook(
        &start_hook_path(),
        &envs,
        r#"{"session_id":"native-S3","source":"startup"}"#,
    );
    assert!(
        !lifecycle_dir.join("ready").exists(),
        "H1: mismatched expected_native_id must fail closed even when payload session_id matches current DB row"
    );
    assert!(
        !lifecycle_dir.join("binding-receipt.json").exists(),
        "H1: mismatched expected_native_id must not write binding-receipt.json"
    );
    run_hook(
        &start_hook_path(),
        &envs,
        r#"{"session_id":"native-S4","source":"clear"}"#,
    );
    let mapped_after_mismatch: String = conn
        .query_row(
            "SELECT agent_session_id FROM manual_sessions WHERE manual_session_id = ?",
            [INSTANCE_ID],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        mapped_after_mismatch, "native-S3",
        "mismatched expected_native_id must fail closed"
    );

    // 6. H1: Stop hook also enforces expected_native_id (chained through binding-receipt.json).
    let resp_dir = temp.path().join("responses-h1");
    fs::create_dir_all(&resp_dir).unwrap();
    let mut stop_envs = envs.to_vec();
    stop_envs.push(("BRAIN_RESPONSE_DIR", resp_dir.to_str().unwrap()));
    stop_envs.push(("BRAIN_RESPONSE_ID", "resp-chain-1"));
    run_hook(
        &stop_hook_path(),
        &stop_envs,
        r#"{"session_id":"native-S3","last_assistant_message":"should not publish"}"#,
    );
    assert!(
        !resp_dir.join("resp-chain-1.json").exists(),
        "H1: stop hook must reject mismatched expected_native_id without writing artifact"
    );
}

#[test]
fn c1_concurrent_post_tool_use_and_stop_never_ab_ba_deadlock() {
    let temp = TempDir::new().expect("tempdir");
    let root = temp.path().canonicalize().expect("canonical tempdir");
    let db_path = root.join("state.db");
    let resp_dir = root.join("responses");
    let obs_dir = root.join("obs");
    fs::create_dir_all(&resp_dir).unwrap();
    fs::create_dir_all(&obs_dir).unwrap();
    fs::set_permissions(&obs_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let obs_path = obs_dir.join("receiver.json");
    let (lifecycle_dir, owner_lock_id, _owner_lock) =
        create_bundle_with_owner_lock(&root.join("bundle"));

    let pid = 9191_u32;
    let pid_str = pid.to_string();
    let rx_instance = "22222222-2222-4222-8222-222222222222";
    let token = "55555555-5555-4555-8555-555555555555";
    drop(brain::state::Db::open_path(&db_path).expect("open db"));
    let conn = Connection::open(&db_path).expect("open conn");
    conn.execute(
        "INSERT INTO brain_sessions
           (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
            workspace_id, actor_id, channel, created_at, last_active_at)
         VALUES ('claude', 'sess-c1', ?1, ?2, 'test', ?3, ?4, 'sms', 1, 1)",
        rusqlite::params![rx_instance, pid, WORKSPACE_ID, ACTOR_ID],
    )
    .unwrap();
    let grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": "nonce-c1",
        "generation": 1,
        "role": "receiver",
        "workspace_id": WORKSPACE_ID,
        "actor_id": ACTOR_ID,
        "channel": "sms",
        "frontend": "claude",
        "owner_lock_id": owner_lock_id,
        "instance_id": rx_instance,
        "pid": pid,
        "expected_native_id": "sess-c1",
        "response_id": "resp-c1"
    });
    write_grant(&lifecycle_dir, &grant);

    let base_envs = [
        ("BRAIN_WORKSPACE_ID", WORKSPACE_ID),
        ("BRAIN_WORKSPACE", "personal"),
        ("BRAIN_ROOT", root.to_str().unwrap()),
        ("BRAIN_ACTOR_ID", ACTOR_ID),
        ("BRAIN_CHANNEL", "sms"),
        ("BRAIN_AGENT_KIND", "claude"),
        ("BRAIN_INSTANCE_ID", rx_instance),
        ("BRAIN_PID", &pid_str),
        ("BRAIN_STATE_DB", db_path.to_str().unwrap()),
        ("BRAIN_RESPONSE_DIR", resp_dir.to_str().unwrap()),
        ("BRAIN_RESPONSE_ID", "resp-c1"),
        ("BRAIN_RECEIVER_JOB_TOKEN", token),
        ("BRAIN_RECEIVER_OBSERVATION_PATH", obs_path.to_str().unwrap()),
        ("BRAIN_LIFECYCLE_DIR", lifecycle_dir.to_str().unwrap()),
        ("BRAIN_LAUNCH_NONCE", "nonce-c1"),
    ];

    // Accept the turn first.
    let accept_payload = format!(
        r#"{{"hook_event_name":"UserPromptSubmit","session_id":"sess-c1","prompt":"hi\n<!-- brain:receiver-job-token={token} -->","prompt_id":"turn-c1"}}"#
    );
    let mut accept_cmd = Command::new("python3");
    accept_cmd
        .arg(observation_bridge_path())
        .arg("--require-write")
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in &base_envs {
        accept_cmd.env(k, v);
    }
    let mut accept_child = accept_cmd.spawn().unwrap();
    accept_child
        .stdin
        .take()
        .unwrap()
        .write_all(accept_payload.as_bytes())
        .unwrap();
    assert!(accept_child.wait().unwrap().success());

    // Spawn overlapping PostToolUse and Stop simultaneously; under the global
    // lock order (state.db BEGIN IMMEDIATE -> obs.lock flock), BOTH finish
    // quickly (< 2s) with zero AB-BA deadlock and Stop publishes the response.
    let started = std::time::Instant::now();
    let mut tool_cmd = Command::new("python3");
    tool_cmd
        .arg(observation_bridge_path())
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut stop_cmd = Command::new("python3");
    stop_cmd
        .arg(stop_hook_path())
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in &base_envs {
        tool_cmd.env(k, v);
        stop_cmd.env(k, v);
    }
    let mut tool_child = tool_cmd.spawn().unwrap();
    let mut stop_child = stop_cmd.spawn().unwrap();
    tool_child
        .stdin
        .take()
        .unwrap()
        .write_all(
            br#"{"hook_event_name":"PostToolUse","session_id":"sess-c1","prompt_id":"turn-c1","tool_use_id":"tool-c1"}"#,
        )
        .unwrap();
    stop_child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"session_id":"sess-c1","last_assistant_message":"c1 reply"}"#)
        .unwrap();
    assert!(tool_child.wait().unwrap().success());
    assert!(stop_child.wait().unwrap().success());
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "C1: concurrent PostToolUse + Stop deadlocked (took {:?})",
        started.elapsed()
    );
    assert!(
        resp_dir.join("resp-c1.json").is_file(),
        "C1: Stop hook must publish reply without AB-BA deadlock"
    );
}

#[test]
fn order_b_paused_stop_and_untracked_skill_grant_lock_serialize_against_revocation() {
    use fs2::FileExt as _;
    let temp = TempDir::new().expect("tempdir");
    let db_path = temp.path().join("state.db");
    let resp_dir = temp.path().join("responses");
    fs::create_dir_all(&resp_dir).expect("mkdir responses");
    let (lifecycle_dir, owner_lock_id, _owner_lock) =
        create_bundle_with_owner_lock(&temp.path().join("bundle"));

    let pid = 7171_u32;
    let pid_str = pid.to_string();
    setup_db(&db_path, "sess-stop-b", Some(pid), "interactive");
    let grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": "nonce-stop-b",
        "generation": 1,
        "role": "manual",
        "workspace_id": WORKSPACE_ID,
        "actor_id": ACTOR_ID,
        "channel": "interactive",
        "frontend": "claude",
        "owner_lock_id": owner_lock_id,
        "instance_id": INSTANCE_ID,
        "pid": pid,
        "response_id": "resp-stop-b"
    });
    write_grant(&lifecycle_dir, &grant);

    // Order B (Stop): Stop bridge wins BEGIN IMMEDIATE and pauses inside its
    // transaction at `sync_directory` before `conn.commit()`. Retirement waits
    // on BEGIN IMMEDIATE until Stop commits, then observes completed state.
    let stop_ready = temp.path().join("stop-b-ready.fifo");
    let stop_go = temp.path().join("stop-b-go.fifo");
    for fifo in [&stop_ready, &stop_go] {
        assert!(Command::new("mkfifo").arg(fifo).status().unwrap().success());
    }
    let stop_wrapper = r#"
import importlib.util, os
spec = importlib.util.spec_from_file_location("stop_hook", os.environ["BRAIN_TEST_HOOK"])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
orig_sync = mod.sync_directory
def paused_sync(path):
    with open(os.environ["BRAIN_TEST_READY"], "w") as f:
        f.write("stop-in-tx")
    with open(os.environ["BRAIN_TEST_GO"], "r") as f:
        f.read()
    return orig_sync(path)
mod.sync_directory = paused_sync
mod.main()
"#;
    let mut stop_child = Command::new("python3")
        .args(["-c", stop_wrapper])
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .env("BRAIN_TEST_HOOK", stop_hook_path())
        .env("BRAIN_TEST_READY", &stop_ready)
        .env("BRAIN_TEST_GO", &stop_go)
        .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
        .env("BRAIN_WORKSPACE", "personal")
        .env("BRAIN_ROOT", temp.path())
        .env("BRAIN_ACTOR_ID", ACTOR_ID)
        .env("BRAIN_CHANNEL", "interactive")
        .env("BRAIN_AGENT_KIND", "claude")
        .env("BRAIN_INSTANCE_ID", INSTANCE_ID)
        .env("BRAIN_PID", &pid_str)
        .env("BRAIN_STATE_DB", &db_path)
        .env("BRAIN_RESPONSE_DIR", &resp_dir)
        .env("BRAIN_RESPONSE_ID", "resp-stop-b")
        .env("BRAIN_LIFECYCLE_DIR", &lifecycle_dir)
        .env("BRAIN_LAUNCH_NONCE", "nonce-stop-b")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn order-b stop");
    stop_child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"session_id":"sess-stop-b","last_assistant_message":"order-b answer"}"#)
        .unwrap();
    assert_eq!(fs::read_to_string(&stop_ready).unwrap(), "stop-in-tx");

    let retire_db = db_path;
    let retire_lifecycle = lifecycle_dir;
    let retire_handle = std::thread::spawn(move || {
        let conn = Connection::open(&retire_db).expect("open retire db");
        conn.busy_timeout(Duration::from_secs(5)).unwrap();
        conn.execute_batch("BEGIN IMMEDIATE").expect("retire lock");
        let status: String = conn
            .query_row(
                "SELECT completion_status FROM brain_sessions WHERE agent_session_id = 'sess-stop-b'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let _ = fs::remove_file(retire_lifecycle.join("grant.json"));
        conn.execute_batch("COMMIT").unwrap();
        status
    });
    fs::write(&stop_go, "go").unwrap();
    assert!(stop_child.wait().unwrap().success());
    assert_eq!(retire_handle.join().unwrap(), "completed");
    assert!(resp_dir.join("resp-stop-b.json").is_file());

    // Untracked skill `grant.lock` serialization: holding exclusive `grant.lock`
    // while unlinking `grant.json` prevents a racing skill start hook from
    // publishing `ready`.
    let (skill_lifecycle, skill_lock_id, _skill_owner_lock) =
        create_bundle_with_owner_lock(&temp.path().join("skill-bundle"));
    let skill_grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": "nonce-skill-race",
        "generation": 1,
        "role": "skill",
        "workspace_id": WORKSPACE_ID,
        "actor_id": ACTOR_ID,
        "channel": "interactive",
        "frontend": "claude",
        "owner_lock_id": skill_lock_id,
    });
    write_grant(&skill_lifecycle, &skill_grant);
    let grant_lock_path = skill_lifecycle.join("grant.lock");
    let grant_lock_file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&grant_lock_path)
        .expect("open skill grant.lock");
    fs::set_permissions(&grant_lock_path, fs::Permissions::from_mode(0o600))
        .expect("chmod skill grant.lock");
    grant_lock_file.lock_exclusive().expect("lock grant.lock");

    let skill_entered = temp.path().join("skill-entered.fifo");
    assert!(Command::new("mkfifo").arg(&skill_entered).status().unwrap().success());
    let skill_wrapper = r#"
import importlib.util, os
spec = importlib.util.spec_from_file_location("hook", os.environ["BRAIN_TEST_HOOK"])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
with open(os.environ["BRAIN_TEST_ENTERED"], "w") as f:
    f.write("skill-entered")
mod.main()
"#;
    let mut skill_child = Command::new("python3")
        .args(["-c", skill_wrapper])
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .env("BRAIN_TEST_HOOK", start_hook_path())
        .env("BRAIN_TEST_ENTERED", &skill_entered)
        .env("BRAIN_WORKSPACE_ID", WORKSPACE_ID)
        .env("BRAIN_WORKSPACE", "personal")
        .env("BRAIN_ROOT", temp.path())
        .env("BRAIN_ACTOR_ID", ACTOR_ID)
        .env("BRAIN_CHANNEL", "interactive")
        .env("BRAIN_AGENT_KIND", "claude")
        .env("BRAIN_LIFECYCLE_DIR", &skill_lifecycle)
        .env("BRAIN_LAUNCH_NONCE", "nonce-skill-race")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn racing skill start");
    skill_child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"session_id":"skill-sess-race","source":"startup"}"#)
        .unwrap();
    assert_eq!(fs::read_to_string(&skill_entered).unwrap(), "skill-entered");
    fs::remove_file(skill_lifecycle.join("grant.json")).unwrap();
    grant_lock_file.unlock().expect("unlock grant.lock");
    assert!(skill_child.wait().unwrap().success());
    assert!(
        !skill_lifecycle.join("ready").exists(),
        "racing untracked skill hook must not publish ready after grant.lock revocation"
    );
}
