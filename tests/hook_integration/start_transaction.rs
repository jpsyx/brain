//! Behavioral integration tests for M2-F10 (commit/receipt/ready atomicity,
//! crash reconciliation, and post-revocation serialization) and M2-F11 (exact
//! expected-native / PID / mapping authority and same-instance foreign-PID lock
//! preservation) in `scripts/agent_session_start_hook.py`.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use brain::state::Db;
use fs2::FileExt;
use rusqlite::Connection;

const WORKSPACE_ID: &str = "11111111-2222-4333-8444-555555555555";
const ACTOR_ID: &str = "actor";

fn start_hook_script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join("agent_session_start_hook.py")
}

fn stop_hook_script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join("agent_session_stop_hook.py")
}

struct GrantFixture {
    _temp: tempfile::TempDir,
    home: PathBuf,
    lifecycle_dir: PathBuf,
    db_path: PathBuf,
    response_dir: PathBuf,
    _owner_lock: fs::File,
    owner_lock_id: String,
    pid: u32,
}

impl GrantFixture {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let home = temp.path().canonicalize().expect("canonicalize tempdir");
        let lifecycle_dir = home.join("lifecycle");
        let response_dir = home.join("responses");
        fs::create_dir_all(&lifecycle_dir).expect("mkdir lifecycle");
        fs::set_permissions(&lifecycle_dir, fs::Permissions::from_mode(0o700)).expect("chmod");
        let owner_lock_path = home.join("owner.lock");
        let owner_lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&owner_lock_path)
            .expect("create owner.lock");
        fs::set_permissions(&owner_lock_path, fs::Permissions::from_mode(0o600)).expect("chmod");
        owner_lock.lock_exclusive().expect("flock owner.lock");
        let meta = owner_lock.metadata().expect("owner.lock metadata");
        let owner_lock_id = format!("{}:{}", meta.dev(), meta.ino());
        let db_path = home.join("state.db");
        drop(Db::open_path(&db_path).expect("open real Db schema"));
        Self {
            _temp: temp,
            home,
            lifecycle_dir,
            db_path,
            response_dir,
            _owner_lock: owner_lock,
            owner_lock_id,
            pid: std::process::id(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn write_grant(
        &self,
        nonce: &str,
        generation: u64,
        role: &str,
        channel: &str,
        instance_id: Option<&str>,
        pid: Option<u32>,
        expected_native_id: Option<&str>,
        response_id: Option<&str>,
    ) {
        let mut grant = serde_json::json!({
            "schema_version": 1,
            "launch_nonce": nonce,
            "generation": generation,
            "role": role,
            "workspace_id": WORKSPACE_ID,
            "actor_id": ACTOR_ID,
            "channel": channel,
            "frontend": "claude",
            "owner_lock_id": self.owner_lock_id,
        });
        if let Some(id) = instance_id {
            grant["instance_id"] = serde_json::json!(id);
        }
        if let Some(p) = pid {
            grant["pid"] = serde_json::json!(p);
        }
        if let Some(exp) = expected_native_id {
            grant["expected_native_id"] = serde_json::json!(exp);
        }
        if let Some(resp) = response_id {
            grant["response_id"] = serde_json::json!(resp);
        }
        let grant_path = self.lifecycle_dir.join("grant.json");
        super::owned::own_grant(&self.lifecycle_dir, &mut grant);
        fs::write(&grant_path, grant.to_string()).expect("write grant.json");
        fs::set_permissions(&grant_path, fs::Permissions::from_mode(0o600)).expect("chmod grant");
    }

    fn insert_brain_session(
        &self,
        session_id: &str,
        instance_id: &str,
        locked_pid: Option<i64>,
        source: &str,
        channel: &str,
    ) {
        let conn = Connection::open(&self.db_path).expect("open db");
        conn.execute(
            "INSERT INTO brain_sessions
               (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
                workspace_id, actor_id, channel, created_at, last_active_at, completion_status)
             VALUES ('claude', ?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, 1, 'active')",
            rusqlite::params![
                session_id,
                instance_id,
                locked_pid,
                source,
                WORKSPACE_ID,
                ACTOR_ID,
                channel
            ],
        )
        .expect("insert brain_session");
    }

    fn insert_manual_mapping(&self, manual_id: &str, session_id: &str) {
        let conn = Connection::open(&self.db_path).expect("open db");
        conn.execute(
            "INSERT INTO manual_sessions
               (manual_session_id, agent_kind, agent_session_id, workspace_id, actor_id,
                channel, title, position, role)
             VALUES (?1, 'claude', ?2, ?3, ?4, 'interactive', 'Main', 0, 'main')",
            rusqlite::params![manual_id, session_id, WORKSPACE_ID, ACTOR_ID],
        )
        .expect("insert manual_session");
    }

    fn manual_mapping(&self, manual_id: &str) -> String {
        let conn = Connection::open(&self.db_path).expect("open db");
        conn.query_row(
            "SELECT agent_session_id FROM manual_sessions WHERE manual_session_id = ?1",
            [manual_id],
            |row| row.get(0),
        )
        .expect("query manual_sessions")
    }

    fn locked_pid(&self, session_id: &str) -> Option<i64> {
        let conn = Connection::open(&self.db_path).expect("open db");
        conn.query_row(
            "SELECT locked_pid FROM brain_sessions WHERE agent_session_id = ?1",
            [session_id],
            |row| row.get(0),
        )
        .ok()
        .flatten()
    }

    fn base_env(
        &self,
        channel: &str,
        instance_id: Option<&str>,
        nonce: &str,
        response_id: Option<&str>,
    ) -> Vec<(String, String)> {
        let mut env = vec![
            ("HOME".into(), self.home.display().to_string()),
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("TMPDIR".into(), self.home.display().to_string()),
            ("BRAIN_WORKSPACE_ID".into(), WORKSPACE_ID.into()),
            ("BRAIN_WORKSPACE".into(), "test".into()),
            ("BRAIN_ROOT".into(), self.home.display().to_string()),
            ("BRAIN_ACTOR_ID".into(), ACTOR_ID.into()),
            ("BRAIN_CHANNEL".into(), channel.into()),
            ("BRAIN_AGENT_KIND".into(), "claude".into()),
            ("BRAIN_PID".into(), self.pid.to_string()),
            (
                "BRAIN_LIFECYCLE_DIR".into(),
                self.lifecycle_dir.display().to_string(),
            ),
            ("BRAIN_LAUNCH_NONCE".into(), nonce.into()),
        ];
        if let Some(id) = instance_id {
            env.push(("BRAIN_INSTANCE_ID".into(), id.into()));
            env.push(("BRAIN_STATE_DB".into(), self.db_path.display().to_string()));
        }
        if let Some(resp) = response_id {
            env.push((
                "BRAIN_RESPONSE_DIR".into(),
                self.response_dir.display().to_string(),
            ));
            env.push(("BRAIN_RESPONSE_ID".into(), resp.into()));
        }
        env
    }

    fn run_start_hook(
        &self,
        channel: &str,
        instance_id: Option<&str>,
        nonce: &str,
        payload: &str,
        python_wrapper: Option<&str>,
    ) {
        let env = self.base_env(channel, instance_id, nonce, Some("resp-1"));
        let mut cmd = Command::new("python3");
        cmd.arg("-B");
        if let Some(wrapper) = python_wrapper {
            cmd.arg("-c").arg(wrapper).arg(start_hook_script());
        } else {
            cmd.arg(start_hook_script());
        }
        let mut child = cmd
            .current_dir(&self.home)
            .env_clear()
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn start hook");
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(payload.as_bytes())
            .expect("write stdin");
        let output = child.wait_with_output().expect("wait start hook");
        assert!(
            output.status.success(),
            "start hook exited non-zero: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn run_stop_hook(&self, channel: &str, instance_id: &str, nonce: &str, payload: &str) {
        let env = self.base_env(channel, Some(instance_id), nonce, Some("resp-1"));
        let mut child = Command::new("python3")
            .arg("-B")
            .arg(stop_hook_script())
            .current_dir(&self.home)
            .env_clear()
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn stop hook");
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(payload.as_bytes())
            .expect("write stdin");
        let output = child.wait_with_output().expect("wait stop hook");
        assert!(
            output.status.success(),
            "stop hook exited non-zero: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn read_receipt_session(&self) -> Option<String> {
        let raw = fs::read_to_string(self.lifecycle_dir.join("binding-receipt.json")).ok()?;
        let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
        val.get("session_id")?.as_str().map(str::to_owned)
    }
}

const FK_ENFORCING_WRAPPER: &str = r"import runpy, sys, sqlite3
orig = sqlite3.connect
def connect(*a, **kw):
    db = orig(*a, **kw)
    db.execute('PRAGMA foreign_keys=ON')
    return db
sqlite3.connect = connect
runpy.run_path(sys.argv[1], run_name='__main__')
";

#[test]
fn m2_f10_sqlite_commit_failure_rolls_back_without_ready_or_receipt() {
    let fx = GrantFixture::new();
    fx.insert_brain_session("prior", "manual-1", Some(i64::from(fx.pid)), "startup", "interactive");
    fx.insert_manual_mapping("manual-1", "prior");
    fx.write_grant(
        "nonce-commit-fail",
        1,
        "manual",
        "interactive",
        Some("manual-1"),
        Some(fx.pid),
        Some("prior"),
        Some("resp-1"),
    );

    // 1. Force a real SQLite deferred FK commit failure on first start.
    let conn = Connection::open(&fx.db_path).expect("open db");
    conn.execute_batch(
        "CREATE TABLE ids(id INTEGER PRIMARY KEY);
         CREATE TABLE audit(id INTEGER REFERENCES ids(id) DEFERRABLE INITIALLY DEFERRED);
         CREATE TRIGGER fail_commit AFTER INSERT ON brain_sessions
         BEGIN INSERT INTO audit VALUES(42); END;",
    )
    .expect("create deferred FK trigger");
    drop(conn);

    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-commit-fail",
        r#"{"session_id":"next","source":"startup"}"#,
        Some(FK_ENFORCING_WRAPPER),
    );

    assert_eq!(
        fx.manual_mapping("manual-1"),
        "prior",
        "M2-F10: SQLite commit failure must leave manual_sessions on prior"
    );
    assert!(
        !fx.lifecycle_dir.join("ready").exists(),
        "M2-F10: uncommitted start must never publish ready"
    );
    assert!(
        !fx.lifecycle_dir.join("binding-receipt.json").exists(),
        "M2-F10: uncommitted start must never publish binding-receipt.json"
    );
    assert_eq!(
        fx.locked_pid("prior"),
        Some(i64::from(fx.pid)),
        "M2-F10: prior lock must remain held after commit rollback"
    );

    // 2. Drop trigger, complete prior -> s1, then re-arm trigger for s1 -> s2
    //    and verify the previous committed binding-receipt.json ("s1") is preserved.
    let conn = Connection::open(&fx.db_path).expect("open db");
    conn.execute_batch("DROP TRIGGER fail_commit;").expect("drop trigger");
    drop(conn);

    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-commit-fail",
        r#"{"session_id":"s1","source":"startup"}"#,
        Some(FK_ENFORCING_WRAPPER),
    );
    assert_eq!(fx.manual_mapping("manual-1"), "s1");
    assert_eq!(fx.read_receipt_session().as_deref(), Some("s1"));
    assert!(fx.lifecycle_dir.join("ready").is_file());

    let conn = Connection::open(&fx.db_path).expect("open db");
    conn.execute_batch(
        "CREATE TRIGGER fail_commit AFTER INSERT ON brain_sessions
         BEGIN INSERT INTO audit VALUES(42); END;",
    )
    .expect("recreate trigger");
    drop(conn);

    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-commit-fail",
        r#"{"session_id":"s2","source":"clear"}"#,
        Some(FK_ENFORCING_WRAPPER),
    );
    assert_eq!(fx.manual_mapping("manual-1"), "s1");
    assert_eq!(
        fx.read_receipt_session().as_deref(),
        Some("s1"),
        "M2-F10: failed second rotation must preserve previous committed binding-receipt.json"
    );
}

#[test]
fn m2_f10_receipt_replace_failure_leaves_no_split_state_or_ready() {
    let fx = GrantFixture::new();
    fx.insert_brain_session("prior", "manual-1", Some(i64::from(fx.pid)), "startup", "interactive");
    fx.insert_manual_mapping("manual-1", "prior");
    fx.write_grant(
        "nonce-receipt-fail",
        1,
        "manual",
        "interactive",
        Some("manual-1"),
        Some(fx.pid),
        Some("prior"),
        Some("resp-1"),
    );

    // Block binding-receipt.json with a directory so os.replace would fail.
    fs::create_dir(fx.lifecycle_dir.join("binding-receipt.json")).expect("mkdir receipt dir");

    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-receipt-fail",
        r#"{"session_id":"next","source":"startup"}"#,
        Some(FK_ENFORCING_WRAPPER),
    );

    assert_eq!(
        fx.manual_mapping("manual-1"),
        "prior",
        "M2-F10: receipt failure must not advance manual_sessions"
    );
    assert!(
        !fx.lifecycle_dir.join("ready").exists(),
        "M2-F10: receipt failure must not publish ready"
    );
    assert_eq!(
        fx.locked_pid("prior"),
        Some(i64::from(fx.pid)),
        "M2-F10: receipt failure must keep prior lock intact"
    );
    assert_eq!(
        fx.locked_pid("next"),
        None,
        "M2-F10: receipt failure must not insert or lock next"
    );
}

#[test]
fn m2_f10_paused_reader_and_both_retirement_orders_block_uncommitted_and_post_revocation_publication()
{
    // Part A: Paused right before Transaction 1 commit -> ready must NOT exist yet.
    // Then retirement runs in the gap AFTER Transaction 1 commit and BEFORE Transaction 2
    // (Order B), so Transaction 2 MUST NOT publish ready or binding-receipt.json!
    let fx = GrantFixture::new();
    fx.insert_brain_session("prior", "manual-1", Some(i64::from(fx.pid)), "startup", "interactive");
    fx.insert_manual_mapping("manual-1", "prior");
    fx.write_grant(
        "nonce-order-b",
        1,
        "manual",
        "interactive",
        Some("manual-1"),
        Some(fx.pid),
        Some("prior"),
        Some("resp-1"),
    );

    let probe_file = fx.home.join("probe.json");
    let wrapper = format!(
        r"import json, os, pathlib, runpy, sqlite3, sys
life = pathlib.Path(os.environ['BRAIN_LIFECYCLE_DIR'])
probe = pathlib.Path({probe:?})
orig_connect = sqlite3.connect
commits = [0]
class WatchingConn(sqlite3.Connection):
    def commit(self):
        commits[0] += 1
        if commits[0] == 1:
            # Paused reader check BEFORE Transaction 1 commits:
            pre_ready = (life / 'ready').exists()
            pre_receipt = (life / 'binding-receipt.json').exists()
            super().commit()
            # Order B retirement in the gap AFTER Transaction 1 COMMIT and BEFORE Transaction 2:
            os.unlink(life / 'grant.json')
            probe.write_text(json.dumps({{'pre_ready': pre_ready, 'pre_receipt': pre_receipt}}))
            return
        super().commit()
def connect(*a, **kw):
    kw['factory'] = WatchingConn
    return orig_connect(*a, **kw)
sqlite3.connect = connect
runpy.run_path(sys.argv[1], run_name='__main__')
",
        probe = probe_file.display().to_string()
    );

    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-order-b",
        r#"{"session_id":"next","source":"startup"}"#,
        Some(&wrapper),
    );

    let probe: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&probe_file).expect("read probe"))
            .expect("parse probe");
    assert_eq!(
        probe["pre_ready"],
        serde_json::json!(false),
        "M2-F10: paused reader must never observe ready before SQLite commit"
    );
    assert_eq!(
        probe["pre_receipt"],
        serde_json::json!(false),
        "M2-F10: paused reader must never observe binding-receipt.json before SQLite commit"
    );
    assert!(
        !fx.lifecycle_dir.join("ready").exists(),
        "M2-F10: retirement in gap between COMMIT and publication must block ready"
    );
    assert!(
        !fx.lifecycle_dir.join("binding-receipt.json").exists(),
        "M2-F10: retirement in gap between COMMIT and publication must block binding-receipt.json"
    );

    // Part B: Order A — revoke grant BEFORE start hook runs.
    let fx_a = GrantFixture::new();
    fx_a.insert_brain_session("prior", "manual-1", Some(i64::from(fx_a.pid)), "startup", "interactive");
    fx_a.insert_manual_mapping("manual-1", "prior");
    fx_a.write_grant(
        "nonce-order-a",
        1,
        "manual",
        "interactive",
        Some("manual-1"),
        Some(fx_a.pid),
        Some("prior"),
        Some("resp-1"),
    );
    fs::remove_file(fx_a.lifecycle_dir.join("grant.json")).expect("revoke grant");

    fx_a.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-order-a",
        r#"{"session_id":"next","source":"startup"}"#,
        Some(FK_ENFORCING_WRAPPER),
    );
    assert_eq!(fx_a.manual_mapping("manual-1"), "prior");
    assert!(!fx_a.lifecycle_dir.join("ready").exists());
    assert!(!fx_a.lifecycle_dir.join("binding-receipt.json").exists());
}

#[test]
fn m2_f10_interruption_between_commit_and_receipt_reconciles_safely() {
    let fx = GrantFixture::new();
    fx.insert_brain_session("prior", "manual-1", Some(i64::from(fx.pid)), "startup", "interactive");
    fx.insert_manual_mapping("manual-1", "prior");
    fx.write_grant(
        "nonce-crash",
        1,
        "manual",
        "interactive",
        Some("manual-1"),
        Some(fx.pid),
        Some("prior"),
        Some("resp-1"),
    );

    // Simulate process interruption immediately after Transaction 1 COMMIT (before Transaction 2
    // publishes binding-receipt.json and ready) by exiting 0 right after super().commit().
    let crash_wrapper = r"import os, runpy, sqlite3, sys
orig_connect = sqlite3.connect
class CrashAfterFirstCommit(sqlite3.Connection):
    def commit(self):
        super().commit()
        os._exit(0)
def connect(*a, **kw):
    kw['factory'] = CrashAfterFirstCommit
    return orig_connect(*a, **kw)
sqlite3.connect = connect
runpy.run_path(sys.argv[1], run_name='__main__')
";

    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-crash",
        r#"{"session_id":"s1","source":"startup"}"#,
        Some(crash_wrapper),
    );

    assert_eq!(fx.manual_mapping("manual-1"), "s1");
    assert!(!fx.lifecycle_dir.join("binding-receipt.json").exists());
    assert!(!fx.lifecycle_dir.join("ready").exists());

    // 1. Forged session "s-forged" MUST still be rejected by stop hook.
    fx.run_stop_hook(
        "interactive",
        "manual-1",
        "nonce-crash",
        r#"{"session_id":"s-forged","last_assistant_message":"forged"}"#,
    );
    assert!(!fx.response_dir.join("resp-1.json").exists());

    // 2. Legitimate stop hook for committed "s1" reconciles via pending receipt and succeeds.
    fx.run_stop_hook(
        "interactive",
        "manual-1",
        "nonce-crash",
        r#"{"session_id":"s1","last_assistant_message":"reconciled answer"}"#,
    );
    assert!(
        fx.response_dir.join("resp-1.json").is_file(),
        "M2-F10: stop hook must reconcile committed rotation s1 after crash before receipt replace"
    );

    // 3. Subsequent rotation s1 -> s2 reconciles cleanly and publishes receipt s2 + ready.
    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-crash",
        r#"{"session_id":"s2","source":"clear"}"#,
        Some(FK_ENFORCING_WRAPPER),
    );
    assert_eq!(fx.manual_mapping("manual-1"), "s2");
    assert_eq!(fx.read_receipt_session().as_deref(), Some("s2"));
    assert!(fx.lifecycle_dir.join("ready").is_file());
    assert!(!fx.lifecycle_dir.join("binding-receipt.pending.json").exists());
}

#[test]
fn m2_f11_same_instance_different_pid_lock_preserved_and_occupied_target_rejected() {
    let fx = GrantFixture::new();
    let other_pid = i64::from(fx.pid) + 1;
    fx.insert_brain_session("prior", "manual-1", Some(i64::from(fx.pid)), "startup", "interactive");
    fx.insert_brain_session("other", "manual-1", Some(other_pid), "startup", "interactive");
    fx.insert_manual_mapping("manual-1", "prior");
    fx.write_grant(
        "nonce-f11-lock",
        1,
        "manual",
        "interactive",
        Some("manual-1"),
        Some(fx.pid),
        Some("prior"),
        Some("resp-1"),
    );

    // 1. Attempting to rotate onto the same-instance / different-PID occupied target "other"
    //    must be rejected with target-conflict.
    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-f11-lock",
        r#"{"session_id":"other","source":"clear"}"#,
        Some(FK_ENFORCING_WRAPPER),
    );
    assert_eq!(
        fx.manual_mapping("manual-1"),
        "prior",
        "M2-F11: rotating onto occupied same-instance different-PID target must be rejected"
    );
    assert_eq!(
        fx.locked_pid("other"),
        Some(other_pid),
        "M2-F11: occupied same-instance different-PID target must keep its lock"
    );
    assert_eq!(fx.locked_pid("prior"), Some(i64::from(fx.pid)));
    assert!(!fx.lifecycle_dir.join("ready").exists());

    // 2. Valid rotation prior -> next must release ONLY prior and preserve other's foreign PID lock.
    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-f11-lock",
        r#"{"session_id":"next","source":"clear"}"#,
        Some(FK_ENFORCING_WRAPPER),
    );
    assert_eq!(fx.manual_mapping("manual-1"), "next");
    assert_eq!(fx.locked_pid("prior"), None);
    assert_eq!(fx.locked_pid("next"), Some(i64::from(fx.pid)));
    assert_eq!(
        fx.locked_pid("other"),
        Some(other_pid),
        "M2-F11: valid rotation must never clear another PID's lock on the same instance"
    );
    assert!(fx.lifecycle_dir.join("ready").is_file());
    assert_eq!(fx.read_receipt_session().as_deref(), Some("next"));
}

#[test]
fn m2_f11_changed_mapping_and_stale_reopened_generation_rejected() {
    // Case 1: manual_sessions already points to "other" owned by pid + 1.
    let fx = GrantFixture::new();
    let other_pid = i64::from(fx.pid) + 1;
    fx.insert_brain_session("prior", "manual-1", Some(i64::from(fx.pid)), "startup", "interactive");
    fx.insert_brain_session("other", "manual-1", Some(other_pid), "startup", "interactive");
    fx.insert_manual_mapping("manual-1", "other");
    fx.write_grant(
        "nonce-f11-changed",
        1,
        "manual",
        "interactive",
        Some("manual-1"),
        Some(fx.pid),
        Some("prior"),
        Some("resp-1"),
    );

    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-f11-changed",
        r#"{"session_id":"next","source":"startup"}"#,
        Some(FK_ENFORCING_WRAPPER),
    );
    assert_eq!(
        fx.manual_mapping("manual-1"),
        "other",
        "M2-F11: hook must not overwrite manual_sessions when mapping points to another row"
    );
    assert_eq!(
        fx.locked_pid("other"),
        Some(other_pid),
        "M2-F11: hook must not clear other PID's lock on changed mapping"
    );
    assert!(!fx.lifecycle_dir.join("ready").exists());
    assert!(!fx.lifecycle_dir.join("binding-receipt.json").exists());

    // Case 2: Same PID reopened generation: manual_sessions moved to "reopened-2" (gen 2),
    // while stale gen 1 still holds expected_native_id = "gen1-prior".
    let fx2 = GrantFixture::new();
    fx2.insert_brain_session("gen1-prior", "manual-1", Some(i64::from(fx2.pid)), "startup", "interactive");
    fx2.insert_brain_session("reopened-2", "manual-1", Some(i64::from(fx2.pid)), "startup", "interactive");
    fx2.insert_manual_mapping("manual-1", "reopened-2");
    fx2.write_grant(
        "nonce-stale-gen1",
        1,
        "manual",
        "interactive",
        Some("manual-1"),
        Some(fx2.pid),
        Some("gen1-prior"),
        Some("resp-1"),
    );

    fx2.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-stale-gen1",
        r#"{"session_id":"stale-next","source":"clear"}"#,
        Some(FK_ENFORCING_WRAPPER),
    );
    assert_eq!(
        fx2.manual_mapping("manual-1"),
        "reopened-2",
        "M2-F11: stale generation must not overwrite reopened manual_sessions mapping"
    );
    assert_eq!(fx2.locked_pid("reopened-2"), Some(i64::from(fx2.pid)));
    assert!(!fx2.lifecycle_dir.join("ready").exists());
    assert!(!fx2.lifecycle_dir.join("binding-receipt.json").exists());
}

#[test]
fn m2_f11_provisional_replacement_preserves_prior_reservation_and_skill_works() {
    // 1. Provisional replacement: prior is reserved by manual_sessions + pid, while
    //    provisional-1 is staged with source='provisional' and locked by pid.
    let fx = GrantFixture::new();
    fx.insert_brain_session("prior", "manual-1", Some(i64::from(fx.pid)), "startup", "interactive");
    fx.insert_brain_session(
        "provisional-1",
        "manual-1",
        Some(i64::from(fx.pid)),
        "provisional",
        "interactive",
    );
    fx.insert_manual_mapping("manual-1", "prior");
    fx.write_grant(
        "nonce-provisional",
        2,
        "manual",
        "interactive",
        Some("manual-1"),
        Some(fx.pid),
        Some("provisional-1"),
        Some("resp-1"),
    );

    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-provisional",
        r#"{"session_id":"provisional-1","source":"startup"}"#,
        Some(FK_ENFORCING_WRAPPER),
    );
    assert_eq!(
        fx.manual_mapping("manual-1"),
        "prior",
        "M2-F11: provisional start must leave manual_sessions on prior until commit_provisional_replacement"
    );
    assert_eq!(
        fx.locked_pid("prior"),
        Some(i64::from(fx.pid)),
        "M2-F11: provisional start must keep prior reservation locked"
    );
    assert_eq!(fx.locked_pid("provisional-1"), Some(i64::from(fx.pid)));
    let prov_source: String = Connection::open(&fx.db_path)
        .unwrap()
        .query_row(
            "SELECT source FROM brain_sessions WHERE agent_session_id = 'provisional-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        prov_source, "provisional",
        "D57-S2: provisional start must preserve source='provisional' for Db::commit_provisional_replacement"
    );
    assert!(fx.lifecycle_dir.join("ready").is_file());
    assert_eq!(fx.read_receipt_session().as_deref(), Some("provisional-1"));

    // Follow-up SessionStart before commit_provisional_replacement must still succeed.
    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-provisional",
        r#"{"session_id":"provisional-1","source":"compact"}"#,
        Some(FK_ENFORCING_WRAPPER),
    );
    let prov_source_after: String = Connection::open(&fx.db_path)
        .unwrap()
        .query_row(
            "SELECT source FROM brain_sessions WHERE agent_session_id = 'provisional-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(prov_source_after, "provisional");
    assert_eq!(fx.manual_mapping("manual-1"), "prior");

    // 2. Untracked skill path still publishes ready cleanly.
    let fx_skill = GrantFixture::new();
    fx_skill.write_grant(
        "nonce-skill",
        1,
        "skill",
        "interactive",
        None,
        None,
        None,
        None,
    );
    fx_skill.run_start_hook(
        "interactive",
        None,
        "nonce-skill",
        r#"{"session_id":"skill-1","source":"startup"}"#,
        None,
    );
    assert!(fx_skill.lifecycle_dir.join("ready").is_file());
}

#[test]
fn m2_f10_receiver_stop_crash_reconciliation_publishes_completed_observation() {
    let fx = GrantFixture::new();
    let rx_instance = "22222222-2222-4222-8222-222222222222";
    let obs_parent = fx.home.join("obs-root").join("obs-dir");
    fs::create_dir_all(&obs_parent).unwrap();
    fs::set_permissions(fx.home.join("obs-root"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&obs_parent, fs::Permissions::from_mode(0o700)).unwrap();
    let obs_path = obs_parent.join("receiver-obs.json");
    fx.insert_brain_session("prior-rx", rx_instance, Some(i64::from(fx.pid)), "startup", "sms");
    {
        let conn = Connection::open(&fx.db_path).expect("open db");
        conn.execute(
            "INSERT INTO receiver_conversations
               (conversation_id, workspace_id, user_id, channel, conversation_key,
                created_at_unix_ms, updated_at_unix_ms)
             VALUES ('conv-rx', ?1, ?2, 'sms', 'sms:conv-rx', 1, 1)",
            rusqlite::params![WORKSPACE_ID, ACTOR_ID],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO receiver_session_registrations
               (workspace_id, conversation_id, agent_kind, actor_id, channel,
                brain_instance_id, registered_session_id)
             VALUES (?1, 'conv-rx', 'claude', ?2, 'sms', ?3, 'prior-rx')",
            rusqlite::params![WORKSPACE_ID, ACTOR_ID, rx_instance],
        )
        .unwrap();
    }
    fx.write_grant(
        "nonce-rx-crash",
        1,
        "receiver",
        "sms",
        Some(rx_instance),
        Some(fx.pid),
        Some("prior-rx"),
        Some("resp-rx"),
    );

    // Crash immediately after Transaction 1 commits prior-rx -> s1-rx (before receipt write).
    let crash_wrapper = r"import os, runpy, sqlite3, sys
orig_connect = sqlite3.connect
class CrashAfterFirstCommit(sqlite3.Connection):
    def commit(self):
        super().commit()
        os._exit(0)
def connect(*a, **kw):
    kw['factory'] = CrashAfterFirstCommit
    return orig_connect(*a, **kw)
sqlite3.connect = connect
runpy.run_path(sys.argv[1], run_name='__main__')
";
    let mut start_env = fx.base_env("sms", Some(rx_instance), "nonce-rx-crash", Some("resp-rx"));
    start_env.push((
        "BRAIN_RECEIVER_JOB_TOKEN".into(),
        "33333333-3333-4333-8333-333333333333".into(),
    ));
    start_env.push((
        "BRAIN_RECEIVER_OBSERVATION_PATH".into(),
        obs_path.display().to_string(),
    ));
    let mut start_child = Command::new("python3")
        .arg("-B")
        .arg("-c")
        .arg(crash_wrapper)
        .arg(start_hook_script())
        .current_dir(&fx.home)
        .env_clear()
        .envs(start_env.clone())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    start_child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(br#"{"session_id":"s1-rx","source":"startup"}"#)
        .unwrap();
    assert!(start_child.wait_with_output().unwrap().status.success());
    assert!(!fx.lifecycle_dir.join("binding-receipt.json").exists());
    assert!(fx.lifecycle_dir.join("binding-receipt.pending.json").is_file());

    // Stop hook invokes receiver_observation_bridge.py --require-write --parent-holds-db-lock
    // and MUST reconcile s1-rx and publish both observation.json and responses/resp-rx.json.
    let mut stop_child = Command::new("python3")
        .arg("-B")
        .arg(stop_hook_script())
        .current_dir(&fx.home)
        .env_clear()
        .envs(start_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    stop_child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(br#"{"session_id":"s1-rx","last_assistant_message":"rx reconciled"}"#)
        .unwrap();
    assert!(stop_child.wait_with_output().unwrap().status.success());
    let hook_logs: String = fs::read_dir(fx.home.join(".cache/brain/logs"))
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| fs::read_to_string(e.ok()?.path()).ok())
        .collect();
    assert!(
        fx.response_dir.join("resp-rx.json").is_file(),
        "D57-S1: receiver Stop must reconcile pending receipt and publish response artifact; logs:\n{hook_logs}"
    );
    let obs: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&obs_path).expect("read receiver obs")).unwrap();
    assert_eq!(obs["phase"], serde_json::json!("completed"));
}

#[test]
fn m2_f10_tx2_gap_receipt_failure_rolls_back_and_guards_foreign_claim_and_gap_stop() {
    // Subcase A: Directory injected at binding-receipt.json AFTER Transaction 1 commit
    // triggers Transaction 2 compensating rollback cleanly.
    let fx = GrantFixture::new();
    fx.insert_brain_session("prior", "manual-1", Some(i64::from(fx.pid)), "startup", "interactive");
    fx.insert_manual_mapping("manual-1", "prior");
    fx.write_grant(
        "nonce-tx2-gap",
        1,
        "manual",
        "interactive",
        Some("manual-1"),
        Some(fx.pid),
        Some("prior"),
        Some("resp-1"),
    );
    let gap_dir_wrapper = r"import os, pathlib, runpy, sqlite3, sys
life = pathlib.Path(os.environ['BRAIN_LIFECYCLE_DIR'])
orig_connect = sqlite3.connect
commits = [0]
class GapDirConn(sqlite3.Connection):
    def commit(self):
        commits[0] += 1
        super().commit()
        if commits[0] == 1:
            (life / 'binding-receipt.json').mkdir()
def connect(*a, **kw):
    kw['factory'] = GapDirConn
    return orig_connect(*a, **kw)
sqlite3.connect = connect
runpy.run_path(sys.argv[1], run_name='__main__')
";
    fx.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-tx2-gap",
        r#"{"session_id":"next","source":"clear"}"#,
        Some(gap_dir_wrapper),
    );
    assert_eq!(
        fx.manual_mapping("manual-1"),
        "prior",
        "D57-S3: Tx 2 gap receipt failure must compensatingly roll back manual_sessions to prior"
    );
    assert_eq!(fx.locked_pid("prior"), Some(i64::from(fx.pid)));
    assert_eq!(fx.locked_pid("next"), None);
    assert!(!fx.lifecycle_dir.join("ready").exists());

    // Subcase B: In the gap, another PID claims unlocked `prior`, AND receipt write fails.
    // Transaction 2 must NOT revert manual_sessions to the foreign-claimed `prior`.
    let fx_b = GrantFixture::new();
    let foreign_pid = i64::from(fx_b.pid) + 77;
    fx_b.insert_brain_session("prior", "manual-1", Some(i64::from(fx_b.pid)), "startup", "interactive");
    fx_b.insert_manual_mapping("manual-1", "prior");
    fx_b.write_grant(
        "nonce-tx2-foreign",
        1,
        "manual",
        "interactive",
        Some("manual-1"),
        Some(fx_b.pid),
        Some("prior"),
        Some("resp-1"),
    );
    let gap_foreign_wrapper = format!(
        r"import os, pathlib, runpy, sqlite3, sys
life = pathlib.Path(os.environ['BRAIN_LIFECYCLE_DIR'])
db_path = os.environ['BRAIN_STATE_DB']
orig_connect = sqlite3.connect
commits = [0]
class GapForeignConn(sqlite3.Connection):
    def commit(self):
        commits[0] += 1
        super().commit()
        if commits[0] == 1:
            c2 = orig_connect(db_path)
            c2.execute('UPDATE brain_sessions SET brain_instance_id=?, locked_pid=? WHERE agent_session_id=?', ('manual-2', {foreign_pid}, 'prior'))
            c2.commit()
            c2.close()
            (life / 'binding-receipt.json').mkdir()
def connect(*a, **kw):
    kw['factory'] = GapForeignConn
    return orig_connect(*a, **kw)
sqlite3.connect = connect
runpy.run_path(sys.argv[1], run_name='__main__')
"
    );
    fx_b.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-tx2-foreign",
        r#"{"session_id":"next","source":"clear"}"#,
        Some(&gap_foreign_wrapper),
    );
    assert_eq!(
        fx_b.manual_mapping("manual-1"),
        "next",
        "D57-S3: Tx 2 must not revert manual_sessions to a prior row claimed by a foreign PID in the gap"
    );
    assert_eq!(fx_b.locked_pid("prior"), Some(foreign_pid));
    assert_eq!(fx_b.locked_pid("next"), Some(i64::from(fx_b.pid)));
    assert!(!fx_b.lifecycle_dir.join("ready").exists());

    // Subcase C: In the gap, Stop marks `next` completed, AND receipt write fails.
    // Transaction 2 must NOT delete/clobber the completed `next` row.
    let fx_c = GrantFixture::new();
    fx_c.insert_brain_session("prior", "manual-1", Some(i64::from(fx_c.pid)), "startup", "interactive");
    fx_c.insert_manual_mapping("manual-1", "prior");
    fx_c.write_grant(
        "nonce-tx2-stop",
        1,
        "manual",
        "interactive",
        Some("manual-1"),
        Some(fx_c.pid),
        Some("prior"),
        Some("resp-1"),
    );
    let gap_stop_wrapper = r"import os, pathlib, runpy, sqlite3, sys
life = pathlib.Path(os.environ['BRAIN_LIFECYCLE_DIR'])
db_path = os.environ['BRAIN_STATE_DB']
orig_connect = sqlite3.connect
commits = [0]
class GapStopConn(sqlite3.Connection):
    def commit(self):
        commits[0] += 1
        super().commit()
        if commits[0] == 1:
            c2 = orig_connect(db_path)
            c2.execute('UPDATE brain_sessions SET completion_status=? WHERE agent_session_id=?', ('completed', 'next'))
            c2.commit()
            c2.close()
            (life / 'binding-receipt.json').mkdir()
def connect(*a, **kw):
    kw['factory'] = GapStopConn
    return orig_connect(*a, **kw)
sqlite3.connect = connect
runpy.run_path(sys.argv[1], run_name='__main__')
";
    fx_c.run_start_hook(
        "interactive",
        Some("manual-1"),
        "nonce-tx2-stop",
        r#"{"session_id":"next","source":"clear"}"#,
        Some(gap_stop_wrapper),
    );
    assert_eq!(
        fx_c.manual_mapping("manual-1"),
        "next",
        "HIGH-3: Tx 2 must not delete or revert a session already marked completed in the gap"
    );
    assert!(!fx_c.lifecycle_dir.join("ready").exists());
}
