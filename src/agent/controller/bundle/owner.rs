//! Process ownership records and conservative reaping policy for launch bundles.

use std::{
    fs::{self, OpenOptions},
    io::{Read as _, Write as _},
    os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _},
    path::Path,
};

use fs2::FileExt as _;
use nix::{errno::Errno, sys::signal::kill, unistd::Pid};
use serde::{Deserialize, Serialize};

use crate::agent::AgentError;

pub(super) const OWNER_SCHEMA_VERSION: u32 = 1;
pub(super) const OWNER_LEASE_NAME: &str = "owner.lock";
pub(super) const OWNER_RECORD_FILE: &str = "owner.json";
pub(super) const OWNER_RECORD_TMP: &str = ".owner.json.tmp";
const MAX_OWNER_RECORD_BYTES: u64 = 16 * 1_024;

/// Observed liveness of an owner or child process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Life {
    Gone,
    Live,
    Unknown,
}

/// Conservative reaping rule: reap ONLY when unlocked and both owner and child
/// are positively confirmed `Gone`.
#[must_use]
pub(crate) const fn may_reap(locked: bool, owner: Life, child: Life) -> bool {
    !locked && matches!(owner, Life::Gone) && matches!(child, Life::Gone)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum SpawnState {
    Preparing,
    Spawning,
    Spawned {
        child_pid: Option<u32>,
        child_start_secs: Option<u64>,
    },
    Exited,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OwnerRecord {
    pub(crate) schema_version: u32,
    pub(crate) launch_nonce: String,
    pub(crate) owner_pid: u32,
    pub(crate) owner_start_secs: Option<u64>,
    pub(crate) spawn: SpawnState,
}

pub(super) fn write_owner_record_atomic(
    bundle_root: &Path,
    record: &OwnerRecord,
) -> Result<(), AgentError> {
    let bytes = serde_json::to_vec(record)
        .map_err(|error| AgentError::Frontend(format!("serialize launch owner record: {error}")))?;
    let tmp_path = bundle_root.join(OWNER_RECORD_TMP);
    let final_path = bundle_root.join(OWNER_RECORD_FILE);
    let _ = fs::remove_file(&tmp_path);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags((nix::fcntl::OFlag::O_NOFOLLOW | nix::fcntl::OFlag::O_CLOEXEC).bits())
        .open(&tmp_path)
        .map_err(|error| AgentError::Frontend(format!("create launch owner temp file: {error}")))?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| AgentError::Frontend(format!("write launch owner record: {error}")))?;
    drop(file);
    fs::rename(&tmp_path, &final_path)
        .map_err(|error| AgentError::Frontend(format!("commit launch owner record: {error}")))?;
    let _ = fs::set_permissions(&final_path, fs::Permissions::from_mode(0o600));
    Ok(())
}

/// Inspect whether `pid` is still alive. If `recorded_start_secs` is present and
/// cannot be verified, returns `Life::Unknown` (fail closed, never falsely reap).
#[must_use]
pub(super) fn inspect_process_life(pid: u32, recorded_start_secs: Option<u64>) -> Life {
    let Ok(raw) = i32::try_from(pid) else {
        return Life::Unknown;
    };
    if raw <= 0 {
        return Life::Unknown;
    }
    match kill(Pid::from_raw(raw), None) {
        Err(Errno::ESRCH) => Life::Gone,
        Ok(()) | Err(Errno::EPERM) => {
            if recorded_start_secs.is_some() {
                // Without a verified OS start-time check, treat a live PID whose
                // birth identity is unconfirmed as Live/Unknown rather than Gone.
                Life::Unknown
            } else {
                Life::Live
            }
        }
        Err(_) => Life::Unknown,
    }
}

/// Evaluate whether `bundle_dir` is strictly safe to reap.
///
/// Holds an exclusive lock on `owner.lock` while checking and returns the lock
/// file on `Some(lock_file)` so callers can reap while still holding the lock.
pub(super) fn try_claim_for_reap(bundle_dir: &Path) -> Option<fs::File> {
    let lock_path = bundle_dir.join(OWNER_LEASE_NAME);
    let lock_meta = fs::symlink_metadata(&lock_path).ok()?;
    if !lock_meta.is_file() || lock_meta.file_type().is_symlink() {
        return None;
    }
    let lock_file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(
            (nix::fcntl::OFlag::O_NOFOLLOW
                | nix::fcntl::OFlag::O_NONBLOCK
                | nix::fcntl::OFlag::O_CLOEXEC)
                .bits(),
        )
        .open(&lock_path)
        .ok()?;
    if lock_file.try_lock_exclusive().is_err() {
        return None;
    }

    let record_path = bundle_dir.join(OWNER_RECORD_FILE);
    let record_meta = fs::symlink_metadata(&record_path).ok()?;
    if !record_meta.is_file()
        || record_meta.file_type().is_symlink()
        || record_meta.len() > MAX_OWNER_RECORD_BYTES
    {
        return None;
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(
            (nix::fcntl::OFlag::O_NOFOLLOW
                | nix::fcntl::OFlag::O_NONBLOCK
                | nix::fcntl::OFlag::O_CLOEXEC)
                .bits(),
        )
        .open(&record_path)
        .ok()?;
    let mut bytes = Vec::new();
    std::io::Read::by_ref(&mut file)
        .take(MAX_OWNER_RECORD_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_OWNER_RECORD_BYTES {
        return None;
    }
    let Ok(record) = serde_json::from_slice::<OwnerRecord>(&bytes) else {
        return None;
    };
    if record.schema_version != OWNER_SCHEMA_VERSION {
        return None;
    }
    let owner_life = inspect_process_life(record.owner_pid, record.owner_start_secs);
    let child_life = match record.spawn {
        SpawnState::Preparing | SpawnState::Exited => Life::Gone,
        SpawnState::Spawning
        | SpawnState::Spawned {
            child_pid: None, ..
        } => Life::Unknown,
        SpawnState::Spawned {
            child_pid: Some(pid),
            child_start_secs,
        } => inspect_process_life(pid, child_start_secs),
    };
    may_reap(false, owner_life, child_life).then_some(lock_file)
}
