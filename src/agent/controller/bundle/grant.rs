//! Private, revocable per-launch grant persisted at `<bundle>/lifecycle/grant.json`.

use std::{
    fs::{self, OpenOptions},
    io::Write as _,
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::agent::AgentError;

pub(super) const GRANT_FILE_NAME: &str = "grant.json";
const GRANT_SCHEMA_VERSION: u32 = 1;

/// Authoritative per-launch grant checked inside hook `BEGIN IMMEDIATE`
/// transactions and atomically unlinked on retirement before bundle cleanup.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct LaunchGrant {
    pub(crate) schema_version: u32,
    pub(crate) launch_nonce: String,
    pub(crate) workspace_id: String,
    pub(crate) actor_id: String,
    pub(crate) channel: String,
    pub(crate) frontend: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) instance_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) response_id: Option<String>,
}

impl LaunchGrant {
    #[must_use]
    pub(crate) fn new(
        launch_nonce: impl Into<String>,
        workspace_id: impl Into<String>,
        actor_id: impl Into<String>,
        channel: impl Into<String>,
        frontend: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: GRANT_SCHEMA_VERSION,
            launch_nonce: launch_nonce.into(),
            workspace_id: workspace_id.into(),
            actor_id: actor_id.into(),
            channel: channel.into(),
            frontend: frontend.into(),
            instance_id: None,
            pid: None,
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
    pub(crate) fn with_response_id(mut self, response_id: Option<String>) -> Self {
        self.response_id = response_id;
        self
    }
}

pub(super) fn grant_path(lifecycle_dir: &Path) -> PathBuf {
    lifecycle_dir.join(GRANT_FILE_NAME)
}

pub(super) fn write_grant_exclusive(lifecycle_dir: &Path, grant: &LaunchGrant) -> Result<(), AgentError> {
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
    Ok(())
}

pub(super) fn revoke_grant_atomic(lifecycle_dir: &Path) -> Result<(), AgentError> {
    let path = grant_path(lifecycle_dir);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AgentError::Frontend(format!(
            "revoke launch grant {}: {error}",
            path.display()
        ))),
    }
}
