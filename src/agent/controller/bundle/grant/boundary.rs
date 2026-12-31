//! The lock that a launch's hooks share with every change to its grant.

use std::{fs, path::Path, time::Duration};

use nix::{
    errno::Errno,
    fcntl::{OFlag, openat},
    sys::stat::{Mode, fstat},
};
use rusqlite::{Connection, ErrorCode};

use super::super::fd::{
    OwnedFd, OwnedLockedFd, current_euid, has_group_or_other_perms, is_regular_mode,
};
use crate::agent::AgentError;

const UNTRACKED_GUARD_NAME: &str = "grant.lock";

/// What to do while a hook holds the lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GrantWait {
    /// Give up at once, so the event loop can handle the next key.
    Immediate,
    /// Wait for the hook, on a worker thread or during an ordered quit.
    Waiting,
}

/// Why a change to a grant did not complete.
#[derive(Debug)]
pub(crate) enum GrantError {
    /// Someone else holds the lock. The same change can succeed later.
    Busy(AgentError),
    Failed(AgentError),
}

impl From<AgentError> for GrantError {
    fn from(error: AgentError) -> Self {
        Self::Failed(error)
    }
}

impl From<GrantError> for AgentError {
    fn from(error: GrantError) -> Self {
        match error {
            GrantError::Busy(error) | GrantError::Failed(error) => error,
        }
    }
}

fn sqlite_error(action: &str, error: &rusqlite::Error) -> GrantError {
    let described = AgentError::Frontend(format!("{action}: {error}"));
    match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => GrantError::Busy(described),
        _ => GrantError::Failed(described),
    }
}

/// Run `operation` as the workspace writer, or under `grant.lock` for a skill,
/// which has no `state_db`.
pub(super) fn with_grant_boundary<T>(
    state_db: Option<&Path>,
    lifecycle_fd: &OwnedFd,
    wait: GrantWait,
    operation: impl FnOnce() -> Result<T, AgentError>,
) -> Result<T, GrantError> {
    let Some(db_path) = state_db else {
        let _guard = lock_untracked(lifecycle_fd, wait)?;
        return operation().map_err(GrantError::Failed);
    };
    let meta = fs::symlink_metadata(db_path).map_err(|error| {
        AgentError::Frontend(format!(
            "inspect state db {} for grant boundary: {error}",
            db_path.display()
        ))
    })?;
    if !meta.file_type().is_file() {
        return Err(GrantError::Failed(AgentError::Frontend(format!(
            "refusing non-regular state db {} for grant boundary",
            db_path.display()
        ))));
    }
    let conn = Connection::open(db_path)
        .map_err(|error| sqlite_error("open state db for grant boundary", &error))?;
    // A new connection waits five seconds unless told otherwise.
    conn.busy_timeout(match wait {
        GrantWait::Immediate => Duration::ZERO,
        GrantWait::Waiting => Duration::from_secs(5),
    })
    .map_err(|error| sqlite_error("configure grant db timeout", &error))?;
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(|error| sqlite_error("acquire grant db write lock", &error))?;
    let result = operation().map_err(GrantError::Failed).and_then(|value| {
        conn.execute_batch("COMMIT")
            .map_err(|error| sqlite_error("commit grant db boundary", &error))?;
        Ok(value)
    });
    if result.is_err() {
        let _ = conn.execute_batch("ROLLBACK");
    }
    result
}

/// Untracked skill launches have no `BRAIN_STATE_DB`: serialize grant
/// write/revoke against `agent_session_start_hook.py`'s `ready` publication
/// using a private `0600` `grant.lock` flock opened relative to `lifecycle_fd`.
fn lock_untracked(lifecycle_fd: &OwnedFd, wait: GrantWait) -> Result<OwnedLockedFd, GrantError> {
    let lock_flags = OFlag::O_RDWR | OFlag::O_CREAT | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    let lock_fd = openat(
        Some(lifecycle_fd.raw()),
        Path::new(UNTRACKED_GUARD_NAME),
        lock_flags,
        Mode::from_bits_truncate(0o600),
    )
    .map(OwnedFd::from_raw)
    .map_err(|error| AgentError::Frontend(format!("open untracked grant lock: {error}")))?;
    let lock_stat = fstat(lock_fd.raw())
        .map_err(|error| AgentError::Frontend(format!("inspect untracked grant lock: {error}")))?;
    if !is_regular_mode(lock_stat.st_mode)
        || lock_stat.st_uid != current_euid()
        || u64::from(lock_stat.st_nlink) != 1
        || has_group_or_other_perms(lock_stat.st_mode)
    {
        return Err(GrantError::Failed(AgentError::Frontend(
            "refusing untrusted untracked grant lock".to_owned(),
        )));
    }
    let locked = match wait {
        GrantWait::Immediate => OwnedLockedFd::try_lock_exclusive(lock_fd),
        GrantWait::Waiting => OwnedLockedFd::lock_exclusive(lock_fd),
    };
    locked.map_err(|(_fd, error)| {
        let described = AgentError::Frontend(format!("lock untracked grant: {error}"));
        match error {
            // An interrupted single try learned nothing about the lock.
            Errno::EWOULDBLOCK | Errno::EINTR => GrantError::Busy(described),
            _ => GrantError::Failed(described),
        }
    })
}
