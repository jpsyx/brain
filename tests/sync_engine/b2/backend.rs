//! Real Backblaze B2 backend for `World::b2(crypt: bool)` (plan unit M7.1).
//!
//! Reads nonproduction credentials from `.env` at the worktree root, keeps
//! them out of logs and panic messages, writes only under
//! `sync-engine-tests/<run uuid>/`, and purges that prefix on drop (including
//! while unwinding from a failed assertion).

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, Once, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use brain_sync::remote::RemoteError;
use brain_sync::remote::daemon::{DaemonSpec, RcloneDaemon, find_rclone};
use serde_json::{Value, json};

/// The worktree's `.env`.
const ENV_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/.env");
/// Every real-B2 test run writes only under this bucket prefix.
pub const TEST_PREFIX: &str = "sync-engine-tests";
/// How long an async purge or leftover listing may take on B2.
const PURGE_LIMIT: Duration = Duration::from_secs(300);
const POLL: Duration = Duration::from_millis(100);

/// Nonproduction B2 credentials. Deliberately not `Debug`.
pub struct B2Env {
    bucket: String,
    key_id: String,
    app_key: String,
}

/// Reads `BRAIN_DEV_B2_*` from `.env`, or returns `None` with a note naming no
/// value when `.env` or any variable is missing.
pub fn b2_env() -> Option<B2Env> {
    let Ok(text) = fs::read_to_string(ENV_FILE) else {
        eprintln!("skipping: no .env at the worktree root");
        return None;
    };
    let vars = parse_env(&text);
    let get = |name: &str| {
        let value = vars.get(name).filter(|value| !value.is_empty()).cloned();
        if value.is_none() {
            eprintln!("skipping: {name} is not set in .env");
        }
        value
    };
    Some(B2Env {
        bucket: get("BRAIN_DEV_B2_BUCKET")?,
        key_id: get("BRAIN_DEV_B2_KEY_ID")?,
        app_key: get("BRAIN_DEV_B2_APP_KEY")?,
    })
}

/// Parses `NAME=value` lines with optional `export ` and optional quotes.
fn parse_env(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.strip_prefix("export ").unwrap_or(line).split_once('='))
        .map(|(name, value)| {
            let value = value.trim();
            let unquoted = ['"', '\'']
                .iter()
                .find_map(|q| value.strip_prefix(*q).and_then(|v| v.strip_suffix(*q)))
                .unwrap_or(value);
            (name.trim().to_owned(), unquoted.to_owned())
        })
        .collect()
}

/// A real-B2 slice (`sync-engine-tests/<run uuid>`) backed by a janitor daemon
/// that purges the prefix when the `World` drops.
pub struct B2Backend {
    env: B2Env,
    run: uuid::Uuid,
    crypt_password: Option<String>,
    janitor: RcloneDaemon,
}

impl B2Backend {
    /// Creates a real-B2 backend rooted at a fresh run UUID, or `None` when
    /// `.env` or `rclone` is missing.
    pub fn new(dir: &Path, crypt: bool) -> Option<Self> {
        let env = b2_env()?;
        let Some(rclone) = find_rclone() else {
            eprintln!("skipping: rclone not on PATH");
            return None;
        };
        register_secrets(&[&env.app_key, &env.key_id, &env.bucket]);
        let crypt_password = crypt.then(|| {
            let clear = uuid::Uuid::new_v4().simple().to_string();
            let obscured = obscure(&rclone, &clear);
            register_secrets(&[&clear, &obscured]);
            obscured
        });
        let run = uuid::Uuid::new_v4();
        let janitor = start_janitor(&rclone, &env, &dir.join("janitor-state"));
        Some(Self {
            env,
            run,
            crypt_password,
            janitor,
        })
    }

    /// The `b2_path` prefix for this run: `sync-engine-tests/<run uuid>`.
    #[must_use]
    pub fn b2_path(&self) -> String {
        format!("{TEST_PREFIX}/{}", self.run)
    }

    /// The `sync` block written into each Mac's `env.json`.
    #[must_use]
    pub fn sync_json(&self) -> Value {
        let mut map = serde_json::Map::new();
        map.insert("enabled".to_owned(), Value::Bool(true));
        map.insert(
            "b2_bucket".to_owned(),
            Value::String(self.env.bucket.clone()),
        );
        map.insert("b2_path".to_owned(), Value::String(self.b2_path()));
        map.insert(
            "b2_key_id".to_owned(),
            Value::String(self.env.key_id.clone()),
        );
        map.insert(
            "b2_app_key".to_owned(),
            Value::String(self.env.app_key.clone()),
        );
        map.insert("protocol".to_owned(), json!(2));
        map.insert("debounce_ms".to_owned(), json!(200));
        if let Some(password) = &self.crypt_password {
            map.insert("crypt_password".to_owned(), Value::String(password.clone()));
        }
        Value::Object(map)
    }

    /// Every object version left under `prefix` of the bucket, hidden versions
    /// included.
    pub fn leftovers(&self, prefix: &str) -> Result<Vec<String>, RemoteError> {
        let body = json!({
            "fs": format!("BRAIN,versions=true:{}", self.env.bucket),
            "remote": prefix,
            "opt": {"recurse": true, "filesOnly": true},
        });
        match self.janitor.rc_raw("operations/list", &body) {
            Ok(reply) => Ok(reply["list"]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item["Path"].as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()),
            Err(RemoteError::NotFound(_)) => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    /// Deletes every version under this run's prefix and confirms none remains.
    pub fn purge(&self) -> Result<(), String> {
        let prefix = self.b2_path();
        let body = json!({
            "fs": format!("BRAIN:{}", self.env.bucket),
            "remote": prefix,
            "_async": true,
        });
        let started = self
            .janitor
            .rc_raw("operations/purge", &body)
            .map_err(|error| format!("starting purge failed: {error}"))?;
        let job = started["jobid"]
            .as_u64()
            .ok_or_else(|| "purge returned no jobid".to_owned())?;
        let deadline = Instant::now() + PURGE_LIMIT;
        loop {
            let status = self
                .janitor
                .rc_raw("job/status", &json!({"jobid": job}))
                .map_err(|error| format!("polling purge failed: {error}"))?;
            if status["finished"].as_bool() == Some(true) {
                if status["success"].as_bool() != Some(true) {
                    let error = status["error"].as_str().unwrap_or("unknown purge error");
                    if !error.contains("directory not found") {
                        return Err(format!("purge failed: {error}"));
                    }
                }
                break;
            }
            if Instant::now() >= deadline {
                return Err(format!("purge timed out after {PURGE_LIMIT:?}"));
            }
            thread::sleep(POLL);
        }
        let left = self
            .leftovers(&prefix)
            .map_err(|error| format!("listing after purge failed: {error}"))?;
        if left.is_empty() {
            Ok(())
        } else {
            Err(format!("{} object versions left after purge", left.len()))
        }
    }
}

fn start_janitor(rclone: &Path, env: &B2Env, state_dir: &Path) -> RcloneDaemon {
    let spec = DaemonSpec {
        rclone: rclone.to_path_buf(),
        env: vec![
            ("RCLONE_CONFIG_BRAIN_TYPE".to_owned(), "b2".to_owned()),
            ("RCLONE_CONFIG_BRAIN_ACCOUNT".to_owned(), env.key_id.clone()),
            ("RCLONE_CONFIG_BRAIN_KEY".to_owned(), env.app_key.clone()),
        ],
        fs: format!("BRAIN:{}", env.bucket),
        legacy_fs: None,
        state_dir: state_dir.to_path_buf(),
        log: brain_sync::log::noop_sink(),
    };
    RcloneDaemon::start(spec).expect("start the B2 janitor daemon")
}

/// Runs `rclone obscure -` on stdin so the password never appears in argv.
fn obscure(rclone: &Path, clear: &str) -> String {
    let mut child = Command::new(rclone)
        .args(["obscure", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("run rclone obscure");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(format!("{clear}\n").as_bytes())
        .expect("write the password");
    let out = child.wait_with_output().expect("rclone obscure");
    assert!(out.status.success(), "rclone obscure failed");
    String::from_utf8(out.stdout)
        .expect("UTF-8")
        .trim()
        .to_owned()
}

static SECRETS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

fn secrets_store() -> &'static Mutex<Vec<String>> {
    SECRETS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Replaces every registered secret in `text`.
#[must_use]
pub fn redact(text: &str) -> String {
    let secrets = secrets_store()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    secrets.iter().fold(text.to_owned(), |text, secret| {
        if secret.is_empty() {
            text
        } else {
            text.replace(secret.as_str(), "<redacted>")
        }
    })
}

/// Registers secrets for panic redaction and installs the panic hook once.
fn register_secrets(values: &[&str]) {
    static HOOK: Once = Once::new();
    {
        let mut store = secrets_store()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for value in values {
            if !value.is_empty() && !store.iter().any(|existing| existing == value) {
                store.push((*value).to_owned());
            }
        }
    }
    HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            let message = info
                .payload()
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| {
                    info.payload()
                        .downcast_ref::<&str>()
                        .map(|s| (*s).to_owned())
                })
                .unwrap_or_else(|| "a panic without a message".to_owned());
            let at = info
                .location()
                .map(|l| format!("{}:{}", l.file(), l.line()))
                .unwrap_or_default();
            eprintln!("panicked at {at}:\n{}", redact(&message));
        }));
    });
}

/// Returns the first line of `rclone version`, or `"unknown"`.
#[must_use]
pub fn rclone_version() -> String {
    let Some(rclone) = find_rclone() else {
        return "unknown".to_owned();
    };
    Command::new(rclone)
        .arg("version")
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| text.lines().next().map(str::trim).map(str::to_owned))
        .unwrap_or_else(|| "unknown".to_owned())
}

/// Lists any leftover object versions under `sync-engine-tests/` in the
/// nonproduction bucket.
pub fn check_all_leftovers() -> Option<Result<Vec<String>, RemoteError>> {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let backend = B2Backend::new(dir.path(), false)?;
    Some(backend.leftovers(TEST_PREFIX))
}
