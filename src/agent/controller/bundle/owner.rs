//! Process ownership records and conservative reaping policy for launch bundles.

use std::{ffi::OsStr, os::fd::RawFd, path::Path};

use nix::{
    errno::Errno,
    fcntl::{OFlag, openat, renameat},
    sys::{
        signal::kill,
        stat::{Mode, fstat},
    },
    unistd::{Pid, UnlinkatFlags, fsync, read, unlinkat},
};
use serde::{Deserialize, Serialize};

use crate::agent::AgentError;

use super::fd::{
    DirIdentity, OwnedFd, OwnedLockedFd, current_euid, dir_flags, fstat_owned_dir,
    is_regular_mode, open_verified_bundle_path, write_private_file_in_dir,
};

pub(super) const OWNER_SCHEMA_VERSION: u32 = 1;
pub(super) const OWNER_LEASE_NAME: &str = "owner.lock";
pub(super) const OWNER_RECORD_FILE: &str = "owner.json";
pub(super) const OWNER_RECORD_TMP: &str = ".owner.json.tmp";
const MAX_OWNER_RECORD_BYTES: usize = 16 * 1_024;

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

/// Claimed stale bundle holding its pinned `(dev, ino, uid)` and exclusive
/// kernel `owner.lock` guard across descriptor-confined removal.
pub(super) struct ClaimedReapBundle {
    pub(super) bundle_id: DirIdentity,
    _lock: OwnedLockedFd,
}

/// Atomically write and rename `owner.json` inside an already-verified `bundle_fd`.
pub(super) fn write_owner_record_in_dir(
    bundle_root: &Path,
    bundle_fd: &OwnedFd,
    record: &OwnerRecord,
) -> Result<(), AgentError> {
    let bytes = serde_json::to_vec(record)
        .map_err(|error| AgentError::Frontend(format!("serialize launch owner record: {error}")))?;
    let _ = unlinkat(
        Some(bundle_fd.raw()),
        Path::new(OWNER_RECORD_TMP),
        UnlinkatFlags::NoRemoveDir,
    );
    write_private_file_in_dir(
        bundle_root,
        bundle_fd,
        OWNER_RECORD_TMP,
        &bytes,
        false,
        "launch owner temp file",
    )?;
    if let Err(error) = renameat(
        Some(bundle_fd.raw()),
        Path::new(OWNER_RECORD_TMP),
        Some(bundle_fd.raw()),
        Path::new(OWNER_RECORD_FILE),
    ) {
        let _ = unlinkat(
            Some(bundle_fd.raw()),
            Path::new(OWNER_RECORD_TMP),
            UnlinkatFlags::NoRemoveDir,
        );
        return Err(AgentError::Frontend(format!(
            "commit launch owner record: {error}"
        )));
    }
    let _ = fsync(bundle_fd.raw());
    Ok(())
}

/// Verify `bundle_root`'s pinned `(dev, ino, uid)` via `openat(O_NOFOLLOW)`
/// and atomically update `owner.json`.
///
/// Returns `Ok(true)` when updated, `Ok(false)` when `bundle_root` is genuinely
/// absent (`ENOENT`), and `Err` on symlink swap, identity mismatch, or I/O error.
pub(super) fn write_owner_record_verified(
    bundle_root: &Path,
    expected_id: DirIdentity,
    record: &OwnerRecord,
) -> Result<bool, AgentError> {
    let Some((_launches_fd, bundle_fd, _bundle_name)) =
        open_verified_bundle_path(bundle_root, expected_id)?
    else {
        return Ok(false);
    };
    write_owner_record_in_dir(bundle_root, &bundle_fd, record)?;
    Ok(true)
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

/// Evaluate whether `launches_fd / bundle_name` is strictly safe to reap.
///
/// Pins `(dev, ino, uid == geteuid())` of the bundle directory BEFORE opening
/// `owner.lock` via `openat`, acquires a non-blocking exclusive `flock`, and
/// returns both the pinned identity and held lock guard on `Some(...)`.
pub(super) fn try_claim_for_reap_at(
    launches_fd: RawFd,
    bundle_name: &OsStr,
) -> Option<ClaimedReapBundle> {
    let bundle_dir_fd = openat(
        Some(launches_fd),
        Path::new(bundle_name),
        dir_flags(),
        Mode::empty(),
    )
    .map(OwnedFd::from_raw)
    .ok()?;
    let bundle_id = fstat_owned_dir(bundle_dir_fd.raw(), "stale bundle root").ok()?;
    let expected_euid = current_euid();

    let lock_flags = OFlag::O_RDWR | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC;
    let lock_fd = openat(
        Some(bundle_dir_fd.raw()),
        Path::new(OWNER_LEASE_NAME),
        lock_flags,
        Mode::empty(),
    )
    .map(OwnedFd::from_raw)
    .ok()?;
    let lock_stat = fstat(lock_fd.raw()).ok()?;
    if !is_regular_mode(lock_stat.st_mode)
        || lock_stat.st_uid != expected_euid
        || u64::from(lock_stat.st_nlink) != 1
    {
        return None;
    }
    let locked = OwnedLockedFd::try_lock_exclusive(lock_fd).ok()?;

    let record_flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC;
    let record_fd = openat(
        Some(bundle_dir_fd.raw()),
        Path::new(OWNER_RECORD_FILE),
        record_flags,
        Mode::empty(),
    )
    .map(OwnedFd::from_raw)
    .ok()?;
    let record_stat = fstat(record_fd.raw()).ok()?;
    if !is_regular_mode(record_stat.st_mode)
        || record_stat.st_uid != expected_euid
        || u64::from(record_stat.st_nlink) != 1
        || record_stat.st_size < 0
        || usize::try_from(record_stat.st_size).ok()? > MAX_OWNER_RECORD_BYTES
    {
        return None;
    }

    let bytes = read_bounded_fd(record_fd.raw(), MAX_OWNER_RECORD_BYTES)?;
    let record = serde_json::from_slice::<OwnerRecord>(&bytes).ok()?;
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
    may_reap(false, owner_life, child_life).then_some(ClaimedReapBundle {
        bundle_id,
        _lock: locked,
    })
}

fn read_bounded_fd(fd: RawFd, max_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        match read(fd, &mut chunk) {
            Ok(0) => return Some(out),
            Ok(n) => {
                if out.len().saturating_add(n) > max_bytes {
                    return None;
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(Errno::EINTR) => {}
            Err(_) => return None,
        }
    }
}
