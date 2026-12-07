//! The opt-in real-B2 harness (plan unit M1.8). Credentials come from `.env`
//! at the worktree root, travel only in the daemon's environment, and are
//! never printed: the panic hook redacts them from every failure message.
//!
//! Each `B2Run` writes only under `sync-engine-tests/<run uuid>/` in the
//! bucket and purges that prefix when it is dropped, also while a failed
//! assertion unwinds.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Once;

use brain_sync::remote::RemoteError;
use brain_sync::remote::daemon::{DaemonSpec, RcloneDaemon, find_rclone};
use serde_json::{Value, json};

/// The worktree's `.env`.
const ENV_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.env");
/// Every run writes under this prefix of the bucket.
pub const TEST_PREFIX: &str = "sync-engine-tests";

/// The nonproduction bucket and its key. Deliberately not `Debug`.
pub struct B2Env {
    bucket: String,
    key_id: String,
    app_key: String,
}

/// Reads the three `BRAIN_DEV_B2_*` values from `.env`. `None`, with a note
/// that names no value, when the file or a variable is missing.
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

/// `NAME=value` lines, with an optional `export ` and optional quotes.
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

/// Which remote a daemon talks to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Plain,
    Crypt,
}

impl Mode {
    pub const BOTH: [Self; 2] = [Self::Plain, Self::Crypt];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Crypt => "crypt",
        }
    }
}

/// One test's slice of the bucket, purged on drop.
pub struct B2Run {
    env: B2Env,
    run: uuid::Uuid,
    rclone: PathBuf,
    crypt_password: String,
    scratch: tempfile::TempDir,
    janitor: Option<RcloneDaemon>,
}

impl B2Run {
    /// A fresh run, or `None` with a note when `.env` or rclone is missing.
    pub fn new() -> Option<Self> {
        let env = b2_env()?;
        let Some(rclone) = find_rclone() else {
            eprintln!("skipping: rclone not on PATH");
            return None;
        };
        redact_panics(&env);
        let crypt_password = obscure(&rclone, &uuid::Uuid::new_v4().simple().to_string());
        let mut run = Self {
            env,
            run: uuid::Uuid::new_v4(),
            rclone,
            crypt_password,
            scratch: tempfile::tempdir().expect("a scratch directory"),
            janitor: None,
        };
        run.janitor = Some(run.daemon(Mode::Plain, "janitor"));
        Some(run)
    }

    /// A local directory for this run's files.
    #[must_use]
    pub fn scratch(&self, name: &str) -> PathBuf {
        let path = self.scratch.path().join(name);
        fs::create_dir_all(&path).expect("create a scratch directory");
        path
    }

    /// The daemon's start parameters, with a state directory named `name`.
    #[must_use]
    pub fn spec(&self, mode: Mode, name: &str) -> DaemonSpec {
        DaemonSpec {
            rclone: self.rclone.clone(),
            env: self.child_env(),
            fs: self.fs(mode),
            legacy_fs: Some(self.legacy_fs(mode)),
            state_dir: self.scratch.path().join("state").join(name),
            log: brain_sync::log::noop_sink(),
        }
    }

    /// Starts a daemon on `mode`'s v2 root. Panics when it cannot start.
    #[must_use]
    pub fn daemon(&self, mode: Mode, name: &str) -> RcloneDaemon {
        RcloneDaemon::start(self.spec(mode, &format!("{}-{name}", mode.name())))
            .expect("start the rclone daemon on B2")
    }

    /// The v2 root.
    #[must_use]
    pub fn fs(&self, mode: Mode) -> String {
        match mode {
            Mode::Plain => format!("{}/brain-sync-v2", self.legacy_fs(mode)),
            Mode::Crypt => "BRAINCRYPT:brain-sync-v2".to_owned(),
        }
    }

    /// The legacy root beside the v2 root.
    #[must_use]
    pub fn legacy_fs(&self, mode: Mode) -> String {
        match mode {
            Mode::Plain => format!("{}/plain", self.run_fs()),
            Mode::Crypt => "BRAINCRYPT:".to_owned(),
        }
    }

    /// `BRAIN:<bucket>/sync-engine-tests/<run uuid>`.
    fn run_fs(&self) -> String {
        format!("BRAIN:{}/{TEST_PREFIX}/{}", self.env.bucket, self.run)
    }

    fn child_env(&self) -> Vec<(String, String)> {
        [
            ("RCLONE_CONFIG_BRAIN_TYPE", "b2".to_owned()),
            ("RCLONE_CONFIG_BRAIN_ACCOUNT", self.env.key_id.clone()),
            ("RCLONE_CONFIG_BRAIN_KEY", self.env.app_key.clone()),
            ("RCLONE_CONFIG_BRAINCRYPT_TYPE", "crypt".to_owned()),
            (
                "RCLONE_CONFIG_BRAINCRYPT_REMOTE",
                format!("{}/crypt", self.run_fs()),
            ),
            (
                "RCLONE_CONFIG_BRAINCRYPT_PASSWORD",
                self.crypt_password.clone(),
            ),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
    }

    fn janitor(&self) -> &RcloneDaemon {
        self.janitor.as_ref().expect("the janitor daemon")
    }

    /// Every object version left under `prefix` of the bucket, hidden ones
    /// included, as keys relative to `prefix`.
    pub fn leftovers(&self, prefix: &str) -> Result<Vec<String>, RemoteError> {
        let body = json!({
            "fs": format!("BRAIN,versions=true:{}", self.env.bucket),
            "remote": prefix,
            "opt": {"recurse": true, "filesOnly": true},
        });
        match self.janitor().rc_raw("operations/list", &body) {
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

    /// Deletes every version under this run's prefix, then checks that none
    /// is left.
    fn purge(&self) -> Result<(), String> {
        let prefix = format!("{TEST_PREFIX}/{}", self.run);
        let body = json!({"fs": format!("BRAIN:{}", self.env.bucket), "remote": prefix});
        match self.janitor().rc_raw("operations/purge", &body) {
            Ok(_) | Err(RemoteError::NotFound(_)) => {}
            Err(error) => return Err(format!("purge failed: {error}")),
        }
        let left = self
            .leftovers(&prefix)
            .map_err(|error| format!("listing after the purge failed: {error}"))?;
        if left.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "{} object versions left after the purge",
                left.len()
            ))
        }
    }
}

impl Drop for B2Run {
    fn drop(&mut self) {
        let outcome = self.purge();
        eprintln!(
            "b2 run purge: {}",
            outcome
                .as_ref()
                .map_or_else(|e| redact(e), |()| "clean".to_owned())
        );
        // A failed purge fails the test, unless it is already failing: a
        // second panic while unwinding would abort the run.
        if let Err(error) = outcome {
            assert!(std::thread::panicking(), "{error}");
        }
    }
}

/// `rclone obscure`, fed on stdin so the password is in no argument list.
pub fn obscure(rclone: &Path, clear: &str) -> String {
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
        .expect("a stdin")
        .write_all(format!("{clear}\n").as_bytes())
        .expect("write the password");
    let out = child.wait_with_output().expect("rclone obscure");
    assert!(out.status.success(), "rclone obscure failed");
    String::from_utf8(out.stdout)
        .expect("UTF-8")
        .trim()
        .to_owned()
}

static SECRETS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Replaces every secret in `text`.
#[must_use]
pub fn redact(text: &str) -> String {
    SECRETS.get().map_or_else(
        || text.to_owned(),
        |secrets| {
            secrets.iter().fold(text.to_owned(), |text, secret| {
                text.replace(secret.as_str(), "<redacted>")
            })
        },
    )
}

/// Installs a panic hook that prints every panic message with the bucket and
/// the key removed.
fn redact_panics(env: &B2Env) {
    static HOOK: Once = Once::new();
    let _ = SECRETS.set(vec![
        env.app_key.clone(),
        env.key_id.clone(),
        env.bucket.clone(),
    ]);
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

/// The job's `core/stats` group.
pub fn job_stats(daemon: &RcloneDaemon, job: brain_sync::JobId) -> Value {
    daemon
        .rc_raw("core/stats", &json!({"group": format!("job/{}", job.0)}))
        .expect("core/stats")
}
