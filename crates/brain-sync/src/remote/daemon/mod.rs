//! The production transport (design 4.8, D5; plan contract 5.7): one
//! long-lived `rclone rcd` child driven over a unix socket.
//!
//! Listing, stat and delete are direct rc calls. Every transfer is an rc call
//! with `_async: true`, so starting one never waits for it.

mod http;
mod jobs;
mod rc;
mod verify;

use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::model::Digest;

use crate::remote::{JobId, JobState, PutMode, Remote, RemoteEntry, RemoteError};

/// How long `start` waits for the first successful `rc/noop`.
const READY: Duration = Duration::from_secs(10);
/// How long `drop` waits after `core/quit` before it kills the child.
const QUIT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(20);
/// The longest socket path used. macOS allows 104 bytes.
const SOCKET_LIMIT: usize = 100;

/// What the daemon needs to start.
#[derive(Clone, Debug)]
pub struct DaemonSpec {
    /// The `rclone` executable.
    pub rclone: PathBuf,
    /// `RCLONE_CONFIG_*` variables for the child only.
    pub env: Vec<(String, String)>,
    /// The v2 root, for example `BRAIN:bucket/path/brain-sync-v2`, or a plain
    /// directory path for a local remote.
    pub fs: String,
    /// The legacy root, for M6.
    pub legacy_fs: Option<String>,
    pub state_dir: PathBuf,
}

/// A running `rclone rcd`. Dropping it stops the child.
#[derive(Debug)]
pub struct RcloneDaemon {
    child: Child,
    socket: PathBuf,
    fs: String,
    state_dir: PathBuf,
    lists: AtomicU64,
    /// Whether the v2 root has no hashes (crypt), asked once.
    hashless: OnceLock<bool>,
    verifier: verify::Verifier,
}

/// The first `rclone` on `PATH`.
#[must_use]
pub fn find_rclone() -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join("rclone"))
        .find(|path| path.is_file())
}

impl RcloneDaemon {
    /// Spawns the daemon and waits until it answers.
    pub fn start(spec: DaemonSpec) -> Result<Self, RemoteError> {
        let io_error =
            |what: &str, error: io::Error| RemoteError::Other(format!("{what}: {error}"));
        fs::create_dir_all(&spec.state_dir)
            .map_err(|e| io_error("create the state directory", e))?;
        let state_dir = std::path::absolute(&spec.state_dir)
            .map_err(|e| io_error("resolve the state directory", e))?;
        let owner = fs::metadata(&state_dir)
            .map_err(|e| io_error("read the state directory", e))?
            .uid();
        let socket = socket_path(&std::env::temp_dir(), &state_dir);
        prepare_socket_dir(&socket, owner)?;
        let child = command(&spec, &socket, &state_dir)
            .spawn()
            .map_err(|error| {
                RemoteError::Unavailable(format!("start {}: {error}", spec.rclone.display()))
            })?;
        let mut daemon = Self {
            child,
            socket,
            fs: spec.fs,
            state_dir,
            lists: AtomicU64::new(0),
            hashless: OnceLock::new(),
            verifier: verify::Verifier::default(),
        };
        daemon.wait_ready()?;
        Ok(daemon)
    }

    /// One rc call with a JSON body, for tests and diagnostics.
    pub fn rc_raw(&self, command: &str, body: &Value) -> Result<Value, RemoteError> {
        self.call(command, body).map_err(rc::classify)
    }

    fn call(&self, command: &str, body: &Value) -> Result<Value, http::Failure> {
        http::post(&self.socket, command, body)
    }

    fn wait_ready(&mut self) -> Result<(), RemoteError> {
        let deadline = Instant::now() + READY;
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(RemoteError::Unavailable(format!(
                    "rclone exited with {status} while starting; see {}",
                    self.state_dir.join("rcd.log").display()
                )));
            }
            if self.call("rc/noop", &json!({})).is_ok() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(RemoteError::Unavailable(format!(
                    "rclone did not answer within {READY:?}; see {}",
                    self.state_dir.join("rcd.log").display()
                )));
            }
            thread::sleep(POLL);
        }
    }

    /// Starts an async rc call and returns its job.
    fn start_job(&self, command: &str, mut body: Value) -> Result<JobId, RemoteError> {
        body["_async"] = Value::Bool(true);
        let reply = self.rc_raw(command, &body)?;
        reply
            .get("jobid")
            .and_then(Value::as_u64)
            .map(JobId)
            .ok_or_else(|| RemoteError::Other(format!("{command}: no jobid in {reply}")))
    }

    /// Starts copying `key` to the local file `dest`.
    fn start_get_into(&self, key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        let (dir, name) = split(dest)?;
        self.start_job(
            "operations/copyfile",
            json!({"srcFs": self.fs, "srcRemote": key, "dstFs": dir, "dstRemote": name, "_config": rc::always()}),
        )
    }

    /// rclone's own view of a job.
    fn rclone_job(&self, id: JobId) -> Result<JobState, RemoteError> {
        let status = match self.call("job/status", &json!({"jobid": id.0})) {
            Ok(status) => status,
            Err(failure) if jobs::unknown(&failure) => {
                return Ok(JobState::Failed("unknown job".to_owned()));
            }
            Err(failure) => return Err(rc::classify(failure)),
        };
        let progress = if jobs::finished(&status) {
            None
        } else {
            Some(self.rc_raw("core/stats", &json!({"group": format!("job/{}", id.0)}))?)
        };
        jobs::state(&status, progress.as_ref())
    }

    fn sub_fs(&self, sub: &str) -> String {
        if self.fs.ends_with(':') || self.fs.ends_with('/') {
            format!("{}{sub}", self.fs)
        } else {
            format!("{}/{sub}", self.fs)
        }
    }
}

/// `<temp>/brain-rcd-<16 hex>/rcd.sock`, the hex from the state directory, or
/// under `/tmp` when that path would be too long.
fn socket_path(temp: &Path, state_dir: &Path) -> PathBuf {
    let digest = Digest(Sha256::digest(state_dir.as_os_str().as_bytes()).into()).to_string();
    let hex = &digest[..16];
    let tail = Path::new(&format!("brain-rcd-{hex}")).join("rcd.sock");
    let path = temp.join(&tail);
    if path.as_os_str().len() <= SOCKET_LIMIT {
        path
    } else {
        Path::new("/tmp").join(tail)
    }
}

/// Creates the socket's private directory, or accepts an existing one with mode
/// 0700 and the expected owner, asks a daemon still listening on a leftover
/// socket to quit, and removes the socket.
fn prepare_socket_dir(socket: &Path, owner: u32) -> Result<(), RemoteError> {
    let dir = socket.parent().unwrap_or(socket);
    let refuse =
        |why: String| RemoteError::Other(format!("socket directory {}: {why}", dir.display()));
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(refuse(error.to_string())),
    }
    let meta = fs::symlink_metadata(dir).map_err(|error| refuse(error.to_string()))?;
    if !meta.is_dir() || meta.uid() != owner || meta.mode() & 0o777 != 0o700 {
        return Err(refuse(format!(
            "refusing a directory with owner {} and mode {:o}",
            meta.uid(),
            meta.mode() & 0o7777
        )));
    }
    // A daemon whose owner crashed may still listen here: ask it to quit
    // (best effort) so unlinking its socket does not orphan it. It removes
    // its socket as it exits, so wait for that rather than race a new one.
    if fs::symlink_metadata(socket).is_ok() && http::post(socket, "core/quit", &json!({})).is_ok() {
        let deadline = Instant::now() + QUIT;
        while fs::symlink_metadata(socket).is_ok() && Instant::now() < deadline {
            thread::sleep(POLL);
        }
    }
    match fs::remove_file(socket) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(refuse(error.to_string())),
        _ => Ok(()),
    }
}

/// The child's command line. Credentials travel only in its environment.
fn command(spec: &DaemonSpec, socket: &Path, state_dir: &Path) -> Command {
    let mut command = Command::new(&spec.rclone);
    command
        .arg("rcd")
        .arg("--rc-addr")
        .arg(format!("unix://{}", socket.display()))
        .arg("--rc-no-auth")
        .args(["--rc-job-expire-duration", "10m"])
        .arg("--log-file")
        .arg(state_dir.join("rcd.log"))
        .args(["--log-level", "NOTICE"])
        .envs(spec.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn split(path: &Path) -> Result<(String, String), RemoteError> {
    let text = |part: Option<&std::ffi::OsStr>| {
        part.and_then(std::ffi::OsStr::to_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| RemoteError::Other(format!("not a UTF-8 file path: {}", path.display())))
    };
    Ok((
        text(path.parent().map(Path::as_os_str))?,
        text(path.file_name())?,
    ))
}

impl Remote for RcloneDaemon {
    fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, RemoteError> {
        let body =
            json!({"fs": self.fs, "remote": prefix.trim_end_matches('/'), "opt": rc::list_opt()});
        let reply = match self.call("operations/list", &body) {
            Ok(reply) => reply,
            Err(http::Failure::Status { status: 404, .. }) => return Ok(Vec::new()),
            Err(failure) => return Err(rc::classify(failure)),
        };
        let items = reply
            .get("list")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut entries = items.iter().map(rc::entry).collect::<Result<Vec<_>, _>>()?;
        entries.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(entries)
    }

    fn stat(&self, key: &str) -> Result<Option<RemoteEntry>, RemoteError> {
        let body = json!({"fs": self.fs, "remote": key, "opt": rc::list_opt()});
        let reply = self.rc_raw("operations/stat", &body)?;
        match reply.get("item") {
            None | Some(Value::Null) => Ok(None),
            Some(item) => rc::entry(item).map(Some),
        }
    }

    fn delete(&self, key: &str) -> Result<(), RemoteError> {
        match self.rc_raw(
            "operations/deletefile",
            &json!({"fs": self.fs, "remote": key}),
        ) {
            Ok(_) | Err(RemoteError::NotFound(_)) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn start_put(&self, src: &Path, key: &str, mode: PutMode) -> Result<JobId, RemoteError> {
        let (dir, name) = split(src)?;
        let (config, verify) = match mode {
            PutMode::Immutable => (rc::immutable(), self.hashless()?),
            PutMode::Overwrite => (rc::always(), false),
        };
        let job = self.start_job(
            "operations/copyfile",
            json!({"srcFs": dir, "srcRemote": name, "dstFs": self.fs, "dstRemote": key, "_config": config}),
        )?;
        if verify {
            self.verifier.watch(job, src, key);
        }
        Ok(job)
    }

    fn start_put_objects(
        &self,
        staging_objects: &Path,
        names: &[String],
    ) -> Result<JobId, RemoteError> {
        // Nothing to upload: skip the sync/copy, which would still list the
        // destination. Never send `FilesFromRaw: []`, which is no filter at all.
        if names.is_empty() {
            return self.start_job("rc/noop", json!({}));
        }
        let src = staging_objects.to_str().ok_or_else(|| {
            RemoteError::Other(format!("not UTF-8: {}", staging_objects.display()))
        })?;
        let n = self.lists.fetch_add(1, Ordering::Relaxed);
        let list = self
            .state_dir
            .join(format!("put-objects-{}-{n}.txt", std::process::id()));
        fs::write(&list, names.join("\n") + "\n")
            .map_err(|error| RemoteError::Other(format!("{}: {error}", list.display())))?;
        // rclone reads the list when it accepts the call, so it can go at once.
        let started = self.start_job(
            "sync/copy",
            json!({
                "srcFs": src,
                "dstFs": self.sub_fs("objects"),
                "_filter": {"FilesFromRaw": [list]},
                "_config": rc::immutable(),
            }),
        );
        let _ = fs::remove_file(&list);
        started
    }

    fn start_get(&self, key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        self.start_get_into(key, dest)
    }

    fn job(&self, id: JobId) -> Result<JobState, RemoteError> {
        self.verified_job(id)
    }

    fn cancel(&self, id: JobId) -> Result<(), RemoteError> {
        self.cancel_verification(id);
        match self.call("job/stop", &json!({"jobid": id.0})) {
            Ok(_) => Ok(()),
            Err(failure) if jobs::unknown(&failure) => {
                Err(RemoteError::NotFound(format!("job {}", id.0)))
            }
            Err(failure) => Err(rc::classify(failure)),
        }
    }

    fn generation(&self) -> Result<String, RemoteError> {
        let reply = self.rc_raw("job/list", &json!({}))?;
        reply
            .get("executeId")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| RemoteError::Other(format!("job/list: no executeId in {reply}")))
    }
}

impl Drop for RcloneDaemon {
    fn drop(&mut self) {
        if self.call("core/quit", &json!({})).is_ok() {
            let deadline = Instant::now() + QUIT;
            while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
                thread::sleep(POLL);
            }
        }
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        if let Some(dir) = self.socket.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

#[cfg(test)]
mod tests;
