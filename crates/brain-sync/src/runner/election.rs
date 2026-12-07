//! The election (plan unit M4.2, contract 5.10, design 4.7): at most one
//! runner per state directory, decided by a non-blocking exclusive `flock`
//! on `<state_dir>/runner.lock`. The holder writes its process ID, start
//! time and version into the file, so a client can name it and the
//! installer can ask it to stop.
//!
//! The lock only decides which process is the runner. Nothing else asks
//! about it (design 4.12). The kernel drops it when the holder dies, so a
//! held lock always belongs to a live process. Rust opens files with
//! `O_CLOEXEC`, so a child such as the rclone daemon never inherits it.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use anyhow::{Context, bail};
use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use crate::clock::{Clock, SystemClock};

/// The election lock file inside the state directory.
pub const LOCK_FILE: &str = "runner.lock";
/// `try_lock` tries this many times before it gives up, and `owner` reads
/// the file this many times before it calls it unreadable: an `owner` probe
/// holds the lock shared for an instant, and a new holder writes the file
/// just after it locks.
const TRIES: u32 = 10;
const PAUSE: Duration = Duration::from_millis(10);

/// The held election lock. Dropping it empties the file, then releases
/// the lock, so `owner` never reads a gone runner's process ID.
pub struct RunnerLock {
    /// Holds the `flock` for as long as it is open.
    file: File,
    state_dir: PathBuf,
    info: RunnerInfo,
    /// Where diagnostic lines go.
    log: crate::log::LogSink,
}

impl std::fmt::Debug for RunnerLock {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RunnerLock")
            .field("state_dir", &self.state_dir)
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

/// What the lock file says about its holder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerInfo {
    pub pid: u32,
    /// When it took the lock, ms since the epoch.
    pub started_ms: i64,
    pub version: String,
}

impl RunnerLock {
    /// The state directory the lock elects a runner for.
    #[must_use]
    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    /// What the holder wrote into the lock file.
    #[must_use]
    pub const fn info(&self) -> &RunnerInfo {
        &self.info
    }
}

/// Takes the election lock for this process, or `None` when another holds
/// it. Creates the state directory and the lock file when missing.
pub fn try_lock(state_dir: &Path, version: &str) -> anyhow::Result<Option<RunnerLock>> {
    try_lock_with_log(state_dir, version, &crate::log::noop_sink())
}

/// [`try_lock`], recording lock contention and release through `log`.
pub fn try_lock_with_log(
    state_dir: &Path,
    version: &str,
    log: &crate::log::LogSink,
) -> anyhow::Result<Option<RunnerLock>> {
    fs::create_dir_all(state_dir)
        .with_context(|| format!("creating the state directory {}", state_dir.display()))?;
    let path = state_dir.join(LOCK_FILE);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("opening the runner lock {}", path.display()))?;
    let mut tries = 0;
    loop {
        tries += 1;
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => break,
            Err(Errno::WOULDBLOCK) if tries < TRIES => {
                crate::log::log_line(
                    log,
                    &format!(
                        "brain-sync election: {} is held; retry {tries}/{TRIES}",
                        path.display()
                    ),
                );
                thread::sleep(PAUSE);
            }
            Err(Errno::WOULDBLOCK) => {
                crate::log::log_line(
                    log,
                    &format!(
                        "brain-sync election: {} stayed held after {TRIES} tries; another runner serves it",
                        path.display()
                    ),
                );
                return Ok(None);
            }
            Err(errno) => {
                crate::log::log_line(
                    log,
                    &format!(
                        "brain-sync election: locking {} failed: {errno}",
                        path.display()
                    ),
                );
                return Err(io::Error::from(errno))
                    .with_context(|| format!("locking {}", path.display()));
            }
        }
    }
    // Empty at once: a probe that finds the lock held must not read the
    // previous holder's process ID.
    file.set_len(0)
        .with_context(|| format!("emptying {}", path.display()))?;
    let info = RunnerInfo {
        pid: std::process::id(),
        started_ms: SystemClock.now_ms(),
        version: version.to_owned(),
    };
    let bytes = serde_json::to_vec(&info)?;
    file.write_all_at(&bytes, 0)
        .and_then(|()| file.set_len(bytes.len() as u64))
        .with_context(|| format!("writing {}", path.display()))?;
    crate::log::log_line(
        log,
        &format!(
            "brain-sync election: took {} pid={}",
            path.display(),
            info.pid
        ),
    );
    Ok(Some(RunnerLock {
        file,
        state_dir: state_dir.to_path_buf(),
        info,
        log: std::sync::Arc::clone(log),
    }))
}

impl RunnerLock {
    /// The sink this lock was taken with.
    #[must_use]
    pub const fn log_sink(&self) -> &crate::log::LogSink {
        &self.log
    }
}

impl Drop for RunnerLock {
    fn drop(&mut self) {
        if let Err(error) = self.file.set_len(0) {
            crate::log::log_line(
                &self.log,
                &format!(
                    "brain-sync election: emptying the lock file on release failed: {error}"
                ),
            );
        } else {
            crate::log::log_line(
                &self.log,
                &format!(
                    "brain-sync election: released the runner lock for {}",
                    self.state_dir.display()
                ),
            );
        }
    }
}

/// The process holding the election lock, or `None` when no process holds
/// it. Never creates a file. Takes the lock shared for an instant to tell.
pub fn owner(state_dir: &Path) -> anyhow::Result<Option<RunnerInfo>> {
    let path = state_dir.join(LOCK_FILE);
    let mut file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("opening {}", path.display()));
        }
    };
    // A holder empties the file just after it locks and just before it
    // lets go, so an empty file is read again after probing once more.
    for _ in 0..TRIES {
        match flock(&file, FlockOperation::NonBlockingLockShared) {
            Ok(()) => return Ok(None),
            Err(Errno::WOULDBLOCK) => {}
            Err(errno) => {
                return Err(io::Error::from(errno))
                    .with_context(|| format!("probing {}", path.display()));
            }
        }
        let mut text = String::new();
        file.rewind()?;
        file.read_to_string(&mut text)
            .with_context(|| format!("reading {}", path.display()))?;
        if let Ok(info) = serde_json::from_str(&text) {
            return Ok(Some(info));
        }
        thread::sleep(PAUSE);
    }
    bail!(
        "the runner lock {} is held but does not name its process",
        path.display()
    )
}
