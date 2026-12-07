//! The production transport (design 4.8, D5; plan contract 5.7): one
//! long-lived `rclone rcd` child driven over a unix socket.
//!
//! Listing, stat and delete are direct rc calls. Every transfer is an rc call
//! with `_async: true`, so starting one never waits for it, and so is a
//! listing that grows with history (`names`, `legacy`).

mod http;
mod jobs;
mod legacy;
mod names;
mod rc;
mod socket;
mod spawn;
mod status;
mod verify;

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::layout;
use crate::remote::{JobId, JobState, PutMode, Remote, RemoteCounts, RemoteEntry, RemoteError};
use socket::{prepare_socket_dir, socket_path};
use spawn::command;

/// How long a daemon may take to exit after `core/quit` (rclone waits
/// 1.5 s): `drop` then kills its child, `start` stops waiting for a stale one.
const QUIT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(20);

/// What the daemon needs to start.
#[derive(Clone)]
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
    /// Where diagnostic lines go ([`crate::log::noop_sink`] to drop them).
    pub log: crate::log::LogSink,
}

impl std::fmt::Debug for DaemonSpec {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `env` carries credentials: name its size, never its contents.
        formatter
            .debug_struct("DaemonSpec")
            .field("rclone", &self.rclone)
            .field("env", &format_args!("<{} variables>", self.env.len()))
            .field("fs", &self.fs)
            .field("legacy_fs", &self.legacy_fs)
            .field("state_dir", &self.state_dir)
            .field("log", &"<sink>")
            .finish()
    }
}

/// A running `rclone rcd`. Dropping it stops the child.
pub struct RcloneDaemon {
    child: Child,
    socket: PathBuf,
    fs: String,
    /// The legacy root, when genesis may read it (M6.2).
    legacy_fs: Option<String>,
    state_dir: PathBuf,
    lists: AtomicU64,
    /// Cumulative remote calls started through this daemon (M7.1).
    remote_calls: AtomicU64,
    /// Cumulative remote downloads started through this daemon (M7.1).
    remote_downloads: AtomicU64,
    /// Whether the v2 root has no hashes (crypt), asked once.
    hashless: OnceLock<bool>,
    verifier: verify::Verifier,
    /// Listing jobs not read yet (M7.5).
    listings: names::Listings,
    /// Where diagnostic lines go.
    log: crate::log::LogSink,
}

impl std::fmt::Debug for RcloneDaemon {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RcloneDaemon")
            .field("socket", &self.socket)
            .field("state_dir", &self.state_dir)
            .finish_non_exhaustive()
    }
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
        // The daemon appends to `rcd.log` forever; move an oversized one
        // aside before spawning. A failed rotation never blocks the start.
        let rcd_log = state_dir.join("rcd.log");
        match crate::log::rotate_if_large(&rcd_log, crate::log::RCD_LOG_MAX_BYTES) {
            Ok(true) => crate::log::log_line(
                &spec.log,
                &format!(
                    "brain-sync daemon: rotated {} past {} bytes",
                    rcd_log.display(),
                    crate::log::RCD_LOG_MAX_BYTES
                ),
            ),
            Ok(false) => {}
            Err(error) => crate::log::log_line(
                &spec.log,
                &format!(
                    "brain-sync daemon: rotating {} failed: {error}",
                    rcd_log.display()
                ),
            ),
        }
        crate::log::log_line(
            &spec.log,
            &format!(
                "brain-sync daemon: spawning {} rcd (env_keys={})",
                spec.rclone.display(),
                spec.env.len()
            ),
        );
        let child = command(&spec, &socket, &state_dir)
            .spawn()
            .map_err(|error| {
                crate::log::log_line(
                    &spec.log,
                    &format!(
                        "brain-sync daemon: spawning {} failed: {error}",
                        spec.rclone.display()
                    ),
                );
                RemoteError::Unavailable(format!("start {}: {error}", spec.rclone.display()))
            })?;
        let mut daemon = Self {
            child,
            socket,
            fs: spec.fs,
            legacy_fs: spec.legacy_fs,
            state_dir,
            lists: AtomicU64::new(0),
            remote_calls: AtomicU64::new(0),
            remote_downloads: AtomicU64::new(0),
            hashless: OnceLock::new(),
            verifier: verify::Verifier::default(),
            listings: names::Listings::default(),
            log: spec.log,
        };
        if let Err(error) = daemon.wait_ready() {
            crate::log::log_line(
                &daemon.log,
                &format!("brain-sync daemon: not ready: {error}"),
            );
            return Err(error);
        }
        crate::log::log_line(
            &daemon.log,
            &format!(
                "brain-sync daemon: ready pid={}",
                daemon.child.id()
            ),
        );
        Ok(daemon)
    }

    /// One rc call with a JSON body, for tests and diagnostics.
    pub fn rc_raw(&self, command: &str, body: &Value) -> Result<Value, RemoteError> {
        self.call(command, body).map_err(rc::classify)
    }

    /// The daemon's process id, for diagnostics and tests.
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    fn call(&self, command: &str, body: &Value) -> Result<Value, http::Failure> {
        http::post(&self.socket, command, body)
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

    pub(super) fn count_call(&self) {
        self.remote_calls.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn count_download(&self, count: u64) {
        self.remote_calls.fetch_add(1, Ordering::Relaxed);
        self.remote_downloads.fetch_add(count, Ordering::Relaxed);
    }

    /// Starts copying `key` to the local file `dest`.
    fn start_get_into(&self, key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        let (dir, name) = split(dest)?;
        self.count_download(1);
        self.start_job(
            "operations/copyfile",
            json!({"srcFs": self.fs, "srcRemote": key, "dstFs": dir, "dstRemote": name, "_config": rc::always()}),
        )
    }

    fn sub_fs(&self, sub: &str) -> String {
        if self.fs.ends_with(':') || self.fs.ends_with('/') {
            format!("{}{sub}", self.fs)
        } else {
            format!("{}/{sub}", self.fs)
        }
    }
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

impl RcloneDaemon {
    /// Starts a `sync/copy` of the listed names from `src` to `dst`. The list
    /// file sits in the state directory; rclone reads it when it accepts the
    /// call, so it is removed at once.
    fn copy_listed(
        &self,
        src: &str,
        dst: &str,
        names: &[String],
        config: &Value,
    ) -> Result<JobId, RemoteError> {
        let n = self.lists.fetch_add(1, Ordering::Relaxed);
        let list = self
            .state_dir
            .join(format!("objects-{}-{n}.txt", std::process::id()));
        fs::write(&list, names.join("\n") + "\n")
            .map_err(|error| RemoteError::Other(format!("{}: {error}", list.display())))?;
        let started = self.start_job(
            "sync/copy",
            json!({
                "srcFs": src,
                "dstFs": dst,
                "_filter": {"FilesFromRaw": [list]},
                "_config": config,
            }),
        );
        let _ = fs::remove_file(&list);
        started
    }
}

fn utf8(path: &Path) -> Result<&str, RemoteError> {
    path.to_str()
        .ok_or_else(|| RemoteError::Other(format!("not UTF-8: {}", path.display())))
}

impl Remote for RcloneDaemon {
    fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, RemoteError> {
        self.count_call();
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
        self.count_call();
        let body = json!({"fs": self.fs, "remote": key, "opt": rc::list_opt()});
        let reply = self.rc_raw("operations/stat", &body)?;
        match reply.get("item") {
            None | Some(Value::Null) => Ok(None),
            Some(item) => rc::entry(item).map(Some),
        }
    }

    fn delete(&self, key: &str) -> Result<(), RemoteError> {
        self.count_call();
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
        // An object's key is its content's SHA-256, so a stored copy needs no
        // byte comparison (contract 5.7), as `start_put_objects` already has.
        let (config, verify) = match mode {
            PutMode::Immutable if layout::is_object(key) => (rc::immutable(), false),
            PutMode::Immutable => (rc::immutable(), self.hashless()?),
            PutMode::Overwrite => (rc::always(), false),
        };
        self.count_call();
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
        // A single object reuses the cached root backend (`self.fs`) via
        // `operations/copyfile` instead of opening a second backend at
        // `self.fs/objects` through `sync/copy`. Objects are content-addressed
        // by SHA-256, so no hashless verification is needed.
        if let [name] = names {
            let src = staging_objects.join(name);
            let (dir, file) = split(&src)?;
            self.count_call();
            return self.start_job(
                "operations/copyfile",
                json!({
                    "srcFs": dir,
                    "srcRemote": file,
                    "dstFs": self.fs,
                    "dstRemote": format!("objects/{name}"),
                    "_config": rc::immutable(),
                }),
            );
        }
        let src = utf8(staging_objects)?;
        self.count_call();
        self.copy_listed(src, &self.sub_fs("objects"), names, &rc::immutable())
    }

    fn start_get(&self, key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        self.start_get_into(key, dest)
    }

    fn start_get_objects(&self, dest: &Path, names: &[String]) -> Result<JobId, RemoteError> {
        if names.is_empty() {
            return self.start_job("rc/noop", json!({}));
        }
        let into = utf8(dest)?;
        self.count_download(names.len() as u64);
        self.copy_listed(&self.sub_fs("objects"), into, names, &rc::download())
    }

    fn job(&self, id: JobId) -> Result<JobState, RemoteError> {
        self.listing_state(id, self.verified_job(id))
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

    fn remote_counts(&self) -> RemoteCounts {
        RemoteCounts {
            calls: self.remote_calls.load(Ordering::Relaxed),
            downloads: self.remote_downloads.load(Ordering::Relaxed),
        }
    }

    fn start_list_names(&self, prefix: &str) -> Result<JobId, RemoteError> {
        self.names_list(prefix)
    }

    fn listed_names(&self, job: JobId, each: &mut dyn FnMut(&str)) -> Result<(), RemoteError> {
        self.names_listed(job, each)
    }

    fn start_list_legacy(&self) -> Result<JobId, RemoteError> {
        self.legacy_list()
    }

    fn legacy_listing(&self, job: JobId) -> Result<Vec<RemoteEntry>, RemoteError> {
        self.legacy_listed(job)
    }

    fn stat_legacy(&self, legacy_key: &str) -> Result<Option<RemoteEntry>, RemoteError> {
        self.legacy_stat(legacy_key)
    }

    fn start_copy_from_legacy(&self, legacy_key: &str, key: &str) -> Result<JobId, RemoteError> {
        self.legacy_copy(legacy_key, key)
    }

    fn start_get_legacy(&self, legacy_key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        self.legacy_get(legacy_key, dest)
    }

    fn start_put_legacy(&self, src: &Path, legacy_key: &str) -> Result<JobId, RemoteError> {
        self.legacy_put(src, legacy_key)
    }
}

impl Drop for RcloneDaemon {
    fn drop(&mut self) {
        let pid = self.child.id();
        match self.call("core/quit", &json!({})) {
            Ok(_) => {
                let deadline = Instant::now() + QUIT;
                while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
                    thread::sleep(POLL);
                }
            }
            Err(error) => crate::log::log_line(
                &self.log,
                &format!("brain-sync daemon: core/quit for pid={pid} failed: {error:?}"),
            ),
        }
        if matches!(self.child.try_wait(), Ok(None)) {
            crate::log::log_line(
                &self.log,
                &format!("brain-sync daemon: pid={pid} did not quit; killing it"),
            );
            if let Err(error) = self.child.kill() {
                crate::log::log_line(
                    &self.log,
                    &format!("brain-sync daemon: killing pid={pid} failed: {error}"),
                );
            }
        }
        match self.child.wait() {
            Ok(status) => crate::log::log_line(
                &self.log,
                &format!("brain-sync daemon: pid={pid} exited status={status}"),
            ),
            Err(error) => crate::log::log_line(
                &self.log,
                &format!("brain-sync daemon: waiting for pid={pid} failed: {error}"),
            ),
        }
        if let Some(dir) = self.socket.parent()
            && let Err(error) = fs::remove_dir_all(dir)
            && error.kind() != io::ErrorKind::NotFound
        {
            crate::log::log_line(
                &self.log,
                &format!(
                    "brain-sync daemon: removing the socket directory {} failed: {error}",
                    dir.display()
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests;
