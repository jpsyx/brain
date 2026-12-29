//! Private, revocable per-launch grant persisted at `<bundle>/lifecycle/grant.json`.
//!
//! Grant creation and revocation are serialized under the workspace `state.db`
//! SQLite `BEGIN IMMEDIATE` write lock (when `state.db` exists) or a private
//! `0600` `grant.lock` flock inside a descriptor-confined `lifecycle/` fd, so
//! bridge processes (`agent_session_start_hook.py`, `agent_session_stop_hook.py`,
//! `receiver_observation_bridge.py`, and delegated JS/TS bridges) can never
//! observe or publish past a revocation boundary and symlinked bundle/lifecycle
//! paths can never be traversed.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use nix::{
    errno::Errno,
    fcntl::{OFlag, openat},
    sys::stat::{Mode, fstat},
    unistd::{UnlinkatFlags, fsync, unlinkat},
};
use rusqlite::Connection;
use serde::Serialize;

use crate::{agent::AgentError, ownership::handle::Ownership};

use super::{
    LIFECYCLE_SUBDIR,
    fd::{
        DirIdentity, OwnedFd, OwnedLockedFd, current_euid, has_group_or_other_perms,
        is_regular_mode, open_verified_bundle_path, open_verified_dir_at,
        write_private_file_in_dir,
    },
};

pub(super) const GRANT_FILE_NAME: &str = "grant.json";
const UNTRACKED_GUARD_NAME: &str = "grant.lock";
const GRANT_SCHEMA_VERSION: u32 = 2;
static NEXT_GRANT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Pinned descriptor anchor for grant creation and revocation.
pub(super) struct BundleGrantTarget<'a> {
    pub(super) bundle_root: &'a Path,
    pub(super) bundle_id: DirIdentity,
    pub(super) lifecycle_id: DirIdentity,
}

impl BundleGrantTarget<'_> {
    fn lifecycle_path(&self) -> PathBuf {
        self.bundle_root.join(LIFECYCLE_SUBDIR)
    }

    fn grant_path(&self) -> PathBuf {
        self.lifecycle_path().join(GRANT_FILE_NAME)
    }
}

/// Allocate the next monotonic per-process launch-grant generation.
#[must_use]
pub(crate) fn next_generation() -> u64 {
    NEXT_GRANT_GENERATION.fetch_add(1, Ordering::Relaxed)
}

/// Authoritative per-launch grant checked inside hook `BEGIN IMMEDIATE`
/// transactions and atomically unlinked on retirement before bundle cleanup.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct LaunchGrant {
    pub(crate) schema_version: u32,
    pub(crate) launch_nonce: String,
    pub(crate) generation: u64,
    pub(crate) role: String,
    pub(crate) workspace_id: String,
    pub(crate) actor_id: String,
    pub(crate) channel: String,
    pub(crate) frontend: String,
    pub(crate) owner_lock_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) instance_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) expected_native_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) response_id: Option<String>,
    /// The exact owning TUI and boot record captured at preparation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tui_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) ownership_db: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) ownership_id: Option<String>,
}

/// Required non-optional identity fields for constructing a [`LaunchGrant`].
pub(crate) struct LaunchGrantIdentity {
    pub(crate) launch_nonce: String,
    pub(crate) generation: u64,
    pub(crate) role: String,
    pub(crate) workspace_id: String,
    pub(crate) actor_id: String,
    pub(crate) channel: String,
    pub(crate) frontend: String,
    pub(crate) owner_lock_id: String,
}

impl LaunchGrant {
    #[must_use]
    pub(crate) fn new(identity: LaunchGrantIdentity) -> Self {
        Self {
            schema_version: GRANT_SCHEMA_VERSION,
            launch_nonce: identity.launch_nonce,
            generation: identity.generation,
            role: identity.role,
            workspace_id: identity.workspace_id,
            actor_id: identity.actor_id,
            channel: identity.channel,
            frontend: identity.frontend,
            owner_lock_id: identity.owner_lock_id,
            instance_id: None,
            pid: None,
            expected_native_id: None,
            response_id: None,
            tui_id: None,
            ownership_db: None,
            ownership_id: None,
        }
    }

    #[must_use]
    pub(crate) fn with_ownership(mut self, ownership: Option<&Ownership>) -> Self {
        if let Some(ownership) = ownership {
            let file = ownership.record_file();
            self.tui_id = Some(ownership.tui_id().to_string());
            self.ownership_db = Some(file.path.clone());
            self.ownership_id = Some(file.identity.clone());
        }
        self
    }

    #[must_use]
    pub(crate) fn with_instance_id(mut self, instance_id: Option<String>) -> Self {
        self.instance_id = instance_id;
        self
    }

    #[must_use]
    pub(crate) const fn with_pid(mut self, pid: Option<u32>) -> Self {
        self.pid = pid;
        self
    }

    #[must_use]
    pub(crate) fn with_expected_native_id(mut self, expected_native_id: Option<String>) -> Self {
        self.expected_native_id = expected_native_id;
        self
    }

    #[must_use]
    pub(crate) fn with_response_id(mut self, response_id: Option<String>) -> Self {
        self.response_id = response_id;
        self
    }
}

/// Write `grant.json` exclusively (`0600`, `O_NOFOLLOW | O_CLOEXEC`), serialized
/// under `state_db`'s SQLite `BEGIN IMMEDIATE` write lock when `state_db` exists,
/// or under `<lifecycle_dir>/grant.lock` (`flock`) for untracked skill launches.
pub(super) fn write_grant_serialized(
    state_db: Option<&Path>,
    target: &BundleGrantTarget<'_>,
    grant: &LaunchGrant,
) -> Result<(), AgentError> {
    let lifecycle_fd = open_verified_lifecycle_dir(target)?.ok_or_else(|| {
        AgentError::Frontend("lifecycle directory missing for launch grant write".to_owned())
    })?;
    with_grant_boundary(state_db, &lifecycle_fd, || {
        write_grant_exclusive(target, &lifecycle_fd, grant)
    })
}

/// Atomically unlink `grant.json`, serialized under `state_db`'s SQLite
/// `BEGIN IMMEDIATE` write lock when `state_db` exists, or under
/// `<lifecycle_dir>/grant.lock` (`flock`) for untracked skill launches.
pub(super) fn revoke_grant_serialized(
    state_db: Option<&Path>,
    target: &BundleGrantTarget<'_>,
) -> Result<(), AgentError> {
    // Verify bundle_root and lifecycle_dir identities via openat(O_NOFOLLOW).
    // Returns Ok(None) ONLY when bundle_root or lifecycle/ is genuinely absent
    // (ENOENT), while failing closed on any symlink swap or identity change.
    let Some(lifecycle_fd) = open_verified_lifecycle_dir(target)? else {
        return Ok(());
    };
    with_grant_boundary(state_db, &lifecycle_fd, || {
        revoke_grant_atomic(target, &lifecycle_fd)
    })
}

fn open_verified_lifecycle_dir(
    target: &BundleGrantTarget<'_>,
) -> Result<Option<OwnedFd>, AgentError> {
    let Some((_launches_fd, bundle_fd, _bundle_name)) =
        open_verified_bundle_path(target.bundle_root, target.bundle_id)?
    else {
        return Ok(None);
    };
    open_verified_dir_at(
        bundle_fd.raw(),
        std::ffi::OsStr::new(LIFECYCLE_SUBDIR),
        target.lifecycle_id,
        "launch lifecycle dir",
    )
}

fn with_grant_boundary<T>(
    state_db: Option<&Path>,
    lifecycle_fd: &OwnedFd,
    operation: impl FnOnce() -> Result<T, AgentError>,
) -> Result<T, AgentError> {
    if let Some(db_path) = state_db {
        let meta = fs::symlink_metadata(db_path).map_err(|error| {
            AgentError::Frontend(format!(
                "inspect state db {} for grant boundary: {error}",
                db_path.display()
            ))
        })?;
        if !meta.file_type().is_file() {
            return Err(AgentError::Frontend(format!(
                "refusing non-regular state db {} for grant boundary",
                db_path.display()
            )));
        }
        let conn = Connection::open(db_path).map_err(|error| {
            AgentError::Frontend(format!("open state db for grant boundary: {error}"))
        })?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(|error| {
            AgentError::Frontend(format!("configure grant db timeout: {error}"))
        })?;
        conn.execute_batch("BEGIN IMMEDIATE").map_err(|error| {
            AgentError::Frontend(format!("acquire grant db write lock: {error}"))
        })?;
        let result = operation();
        return match result {
            Ok(value) => {
                if let Err(error) = conn.execute_batch("COMMIT") {
                    let _ = conn.execute_batch("ROLLBACK");
                    return Err(AgentError::Frontend(format!(
                        "commit grant db boundary: {error}"
                    )));
                }
                Ok(value)
            }
            Err(error) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(error)
            }
        };
    }

    // Untracked skill launches have no `BRAIN_STATE_DB`: serialize grant
    // write/revoke against `agent_session_start_hook.py`'s `ready` publication
    // using a private `0600` `grant.lock` flock opened relative to `lifecycle_fd`.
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
        return Err(AgentError::Frontend(
            "refusing untrusted untracked grant lock".to_owned(),
        ));
    }
    let _guard = OwnedLockedFd::lock_exclusive(lock_fd)
        .map_err(|(_fd, error)| AgentError::Frontend(format!("lock untracked grant: {error}")))?;
    operation()
}

fn write_grant_exclusive(
    target: &BundleGrantTarget<'_>,
    lifecycle_fd: &OwnedFd,
    grant: &LaunchGrant,
) -> Result<(), AgentError> {
    let bytes = serde_json::to_vec(grant)
        .map_err(|error| AgentError::Frontend(format!("serialize launch grant: {error}")))?;
    write_private_file_in_dir(
        &target.lifecycle_path(),
        lifecycle_fd,
        GRANT_FILE_NAME,
        &bytes,
        true,
        "launch grant",
    )
}

fn revoke_grant_atomic(
    target: &BundleGrantTarget<'_>,
    lifecycle_fd: &OwnedFd,
) -> Result<(), AgentError> {
    match unlinkat(
        Some(lifecycle_fd.raw()),
        Path::new(GRANT_FILE_NAME),
        UnlinkatFlags::NoRemoveDir,
    ) {
        Ok(()) => sync_directory(lifecycle_fd),
        Err(Errno::ENOENT) => Ok(()),
        Err(error) => Err(AgentError::Frontend(format!(
            "revoke launch grant {}: {error}",
            target.grant_path().display()
        ))),
    }
}

fn sync_directory(lifecycle_fd: &OwnedFd) -> Result<(), AgentError> {
    fsync(lifecycle_fd.raw())
        .map_err(|error| AgentError::Frontend(format!("sync lifecycle dir: {error}")))
}
