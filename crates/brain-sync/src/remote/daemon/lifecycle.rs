//! Daemon spawn, `rcd.log` rotation, readiness, and shutdown.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::PathBuf;
use std::process::Child;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU64;
use std::thread;
use std::time::Instant;

use rustix::process::{Pid, Signal, kill_process};

use super::socket::{prepare_socket_dir, quit_late_daemon, socket_path};
use super::spawn::{NotReady, command};
use super::{DaemonSpec, POLL, QUIT, RcloneDaemon, START_ATTEMPTS, names, verify};
use crate::remote::RemoteError;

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
        let mut attempt = 1;
        loop {
            prepare_socket_dir(&socket, owner)?;
            let mut daemon = Self::spawn(&spec, socket.clone(), state_dir.clone())?;
            match daemon.wait_ready() {
                Ok(()) => {
                    crate::log::log_line(
                        &daemon.log,
                        &format!("brain-sync daemon: ready pid={}", daemon.child.id()),
                    );
                    daemon.fs = spec.fs;
                    daemon.legacy_fs = spec.legacy_fs;
                    return Ok(daemon);
                }
                // A crashed owner's daemon that was still starting can bind
                // the socket after `prepare_socket_dir` looked, so ours cannot.
                // Quit that one before ours is dropped and unlinks its socket.
                Err(NotReady::Displaced(error)) if attempt < START_ATTEMPTS => {
                    crate::log::log_line(
                        &daemon.log,
                        &format!("brain-sync daemon: displaced on attempt {attempt}: {error}"),
                    );
                    quit_late_daemon(&socket);
                    attempt += 1;
                }
                Err(not_ready) => {
                    let error = not_ready.into_error();
                    crate::log::log_line(
                        &daemon.log,
                        &format!("brain-sync daemon: not ready: {error}"),
                    );
                    return Err(error);
                }
            }
        }
    }

    fn spawn(spec: &DaemonSpec, socket: PathBuf, state_dir: PathBuf) -> Result<Self, RemoteError> {
        crate::log::log_line(
            &spec.log,
            &format!(
                "brain-sync daemon: spawning {} rcd (env_keys={})",
                spec.rclone.display(),
                spec.env.len()
            ),
        );
        let child = command(spec, &socket, &state_dir)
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
        Ok(Self {
            child,
            socket,
            fs: String::new(),
            legacy_fs: None,
            state_dir,
            lists: AtomicU64::new(0),
            remote_calls: AtomicU64::new(0),
            remote_downloads: AtomicU64::new(0),
            hashless: OnceLock::new(),
            verifier: verify::Verifier::default(),
            listings: names::Listings::default(),
            log: spec.log.clone(),
        })
    }
}

/// Asks `child` to exit with `SIGTERM`, unless it already has: once it is
/// reaped, its process id may name another process.
fn terminate(child: &mut Child) -> io::Result<()> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    kill_process(Pid::from_child(child), Signal::TERM).map_err(io::Error::from)
}

impl Drop for RcloneDaemon {
    fn drop(&mut self) {
        let pid = self.child.id();
        // A signal, not `core/quit`: rclone runs the same exit handlers for
        // both, but sleeps 1.5 s after answering `core/quit`.
        match terminate(&mut self.child) {
            Ok(()) => {
                let deadline = Instant::now() + QUIT;
                while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
                    thread::sleep(POLL);
                }
            }
            Err(error) => crate::log::log_line(
                &self.log,
                &format!("brain-sync daemon: stopping pid={pid} failed: {error}"),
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
