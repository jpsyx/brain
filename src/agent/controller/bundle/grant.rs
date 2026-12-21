//! Private, revocable per-launch grant persisted at `<bundle>/lifecycle/grant.json`.
//!
//! Grant creation and revocation are serialized under the workspace `state.db`
//! SQLite `BEGIN IMMEDIATE` write lock (when `state.db` exists) so bridge
//! processes (`agent_session_start_hook.py`, `agent_session_stop_hook.py`,
//! `receiver_observation_bridge.py`, and delegated JS/TS bridges) can never
//! observe or publish past a revocation boundary.

use std::{
    fs::{self, File, OpenOptions},
    io::Write as _,
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use fs2::FileExt as _;
use rusqlite::Connection;
use serde::Serialize;

use crate::agent::AgentError;

pub(super) const GRANT_FILE_NAME: &str = "grant.json";
const UNTRACKED_GUARD_NAME: &str = "grant.lock";
const GRANT_SCHEMA_VERSION: u32 = 1;
static NEXT_GRANT_GENERATION: AtomicU64 = AtomicU64::new(1);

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
        }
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

pub(super) fn grant_path(lifecycle_dir: &Path) -> PathBuf {
    lifecycle_dir.join(GRANT_FILE_NAME)
}

/// Write `grant.json` exclusively (`0600`, `O_NOFOLLOW | O_CLOEXEC`), serialized
/// under `state_db`'s SQLite `BEGIN IMMEDIATE` write lock when `state_db` exists,
/// or under `<lifecycle_dir>/grant.lock` (`flock`) for untracked skill launches.
pub(super) fn write_grant_serialized(
    state_db: Option<&Path>,
    lifecycle_dir: &Path,
    grant: &LaunchGrant,
) -> Result<(), AgentError> {
    with_grant_boundary(state_db, lifecycle_dir, || {
        write_grant_exclusive(lifecycle_dir, grant)
    })
}

/// Atomically unlink `grant.json`, serialized under `state_db`'s SQLite
/// `BEGIN IMMEDIATE` write lock when `state_db` exists, or under
/// `<lifecycle_dir>/grant.lock` (`flock`) for untracked skill launches.
pub(super) fn revoke_grant_serialized(
    state_db: Option<&Path>,
    lifecycle_dir: &Path,
) -> Result<(), AgentError> {
    if state_db.is_none()
        && matches!(
            fs::symlink_metadata(lifecycle_dir),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        )
    {
        return Ok(());
    }
    with_grant_boundary(state_db, lifecycle_dir, || {
        revoke_grant_atomic(lifecycle_dir)
    })
}

fn with_grant_boundary<T>(
    state_db: Option<&Path>,
    lifecycle_dir: &Path,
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
    // using a private `0600` `grant.lock` flock inside `lifecycle_dir`.
    let lock_path = lifecycle_dir.join(UNTRACKED_GUARD_NAME);
    let lock_file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags((nix::fcntl::OFlag::O_NOFOLLOW | nix::fcntl::OFlag::O_CLOEXEC).bits())
        .open(&lock_path)
        .map_err(|error| {
            AgentError::Frontend(format!(
                "open untracked grant lock {}: {error}",
                lock_path.display()
            ))
        })?;
    lock_file.lock_exclusive().map_err(|error| {
        AgentError::Frontend(format!(
            "lock untracked grant {}: {error}",
            lock_path.display()
        ))
    })?;
    let result = operation();
    let _ = fs2::FileExt::unlock(&lock_file);
    result
}

fn write_grant_exclusive(lifecycle_dir: &Path, grant: &LaunchGrant) -> Result<(), AgentError> {
    let path = grant_path(lifecycle_dir);
    let bytes = serde_json::to_vec(grant)
        .map_err(|error| AgentError::Frontend(format!("serialize launch grant: {error}")))?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags((nix::fcntl::OFlag::O_NOFOLLOW | nix::fcntl::OFlag::O_CLOEXEC).bits())
        .open(&path)
        .map_err(|error| AgentError::Frontend(format!("create launch grant: {error}")))?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| AgentError::Frontend(format!("write launch grant: {error}")))?;
    sync_directory(lifecycle_dir)?;
    Ok(())
}

fn revoke_grant_atomic(lifecycle_dir: &Path) -> Result<(), AgentError> {
    let path = grant_path(lifecycle_dir);
    match fs::remove_file(&path) {
        Ok(()) => {
            sync_directory(lifecycle_dir)?;
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AgentError::Frontend(format!(
            "revoke launch grant {}: {error}",
            path.display()
        ))),
    }
}

fn sync_directory(dir: &Path) -> Result<(), AgentError> {
    let handle = File::open(dir)
        .map_err(|error| AgentError::Frontend(format!("open lifecycle dir for sync: {error}")))?;
    handle
        .sync_all()
        .map_err(|error| AgentError::Frontend(format!("sync lifecycle dir: {error}")))
}
