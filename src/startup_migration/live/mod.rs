//! Kernel-locked live process records for long-running Brain TUIs and servers.

mod scan;
#[cfg(test)]
mod tests;

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use fs2::FileExt as _;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::compat::{CompatSubject, RUNTIME_COMPAT_EPOCH};
use crate::workspace::WorkspaceId;

pub use scan::{scan_live_instances, stop_idle_background_server};

pub(super) const RECORD_SCHEMA_VERSION: u32 = 1;

/// Process role recorded in a live Brain lock file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LiveKind {
    Tui,
    Server,
}

/// JSON payload serialized inside each kernel-flocked file under `~/.cache/brain/live/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveRecord {
    pub schema_version: u32,
    pub kind: LiveKind,
    pub pid: u32,
    pub version: String,
    pub compat_epoch: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
}

/// Discovered live Brain TUI or shared server reported by [`scan_live_instances`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveInstance {
    pub kind: LiveKind,
    pub pid: u32,
    pub version: Option<String>,
    pub compat_epoch: u32,
    pub workspace_id: Option<WorkspaceId>,
    pub workspace_name: Option<String>,
}

impl LiveInstance {
    /// Human-readable description shown in install deferral, downgrade, and block messages.
    #[must_use]
    pub fn label(&self) -> String {
        match (self.kind, self.workspace_name.as_deref()) {
            (LiveKind::Tui, Some(name)) => format!("TUI {name} (pid {})", self.pid),
            (LiveKind::Tui, None) => format!("TUI (pid {})", self.pid),
            (LiveKind::Server, _) => format!("server (pid {})", self.pid),
        }
    }

    /// Projects this live process into the pure compatibility planner's input type.
    #[must_use]
    pub(crate) fn as_compat_subject(&self) -> CompatSubject {
        CompatSubject {
            label: self.label(),
            compat_epoch: self.compat_epoch,
        }
    }
}

/// Process-lifetime OS lock proving this TUI or shared server is alive.
pub struct LiveGuard {
    _file: File,
    path: PathBuf,
}

impl LiveGuard {
    /// Registers the current process as a live TUI for `workspace_id` and `workspace_name`.
    pub fn register_tui(
        home: &Path,
        workspace_id: WorkspaceId,
        workspace_name: &str,
    ) -> Result<Self> {
        Self::register_at(
            home,
            &LiveRecord {
                schema_version: RECORD_SCHEMA_VERSION,
                kind: LiveKind::Tui,
                pid: std::process::id(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                compat_epoch: RUNTIME_COMPAT_EPOCH,
                workspace_id: Some(workspace_id),
                workspace_name: Some(workspace_name.to_owned()),
            },
        )
    }

    /// Registers the current process as the live shared Brain HTTP server.
    pub fn register_server(home: &Path) -> Result<Self> {
        Self::register_at(
            home,
            &LiveRecord {
                schema_version: RECORD_SCHEMA_VERSION,
                kind: LiveKind::Server,
                pid: std::process::id(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                compat_epoch: RUNTIME_COMPAT_EPOCH,
                workspace_id: None,
                workspace_name: None,
            },
        )
    }

    /// Creates, exclusively flocks, and writes a live process record under `home`.
    pub fn register_at(home: &Path, record: &LiveRecord) -> Result<Self> {
        let live_directory = prepare_live_dir(home)?;
        let prefix = match record.kind {
            LiveKind::Tui => "tui",
            LiveKind::Server => "server",
        };
        let path = live_directory.join(format!("{prefix}-{}-{}.lock", record.pid, Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
            .open(&path)
            .with_context(|| format!("creating live record {}", path.display()))?;
        file.try_lock_exclusive()
            .with_context(|| format!("locking live record {}", path.display()))?;
        let bytes = serde_json::to_vec(record).context("serializing live process record")?;
        file.write_all(&bytes)
            .with_context(|| format!("writing live record {}", path.display()))?;
        file.flush()
            .with_context(|| format!("flushing live record {}", path.display()))?;
        Ok(Self { _file: file, path })
    }

    /// This lock's file name, which the ownership record stores.
    #[must_use]
    pub fn lock_name(&self) -> &str {
        self.path
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .unwrap_or_default()
    }
}

/// Whether the live lock `name` is held. `None` when that cannot be checked.
/// The kernel drops the lock when its TUI ends, however it ends.
#[must_use]
pub fn lock_held(home: &Path, name: &str) -> Option<bool> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return None;
    }
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(live_dir(home).join(name));
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    if !file.metadata().ok().is_some_and(|meta| meta.is_file()) {
        return None;
    }
    match fs2::FileExt::try_lock_shared(&file) {
        Ok(()) => Some(false),
        Err(error) if error.kind() == fs2::lock_contended_error().kind() => Some(true),
        Err(_) => None,
    }
}

impl Drop for LiveGuard {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            crate::logging::log(format!(
                "live guard removal failed path={} error={error}",
                self.path.display()
            ));
        }
    }
}

/// Returns the `~/.cache/brain/live` directory path under `home`.
#[must_use]
pub(crate) fn live_dir(home: &Path) -> PathBuf {
    home.join(".cache/brain/live")
}

/// Ensures `~/.cache/brain/live` exists with `0o700` permissions owned by `home`'s UID.
pub(crate) fn prepare_live_dir(home: &Path) -> Result<PathBuf> {
    let cache = home.join(".cache/brain");
    crate::skills::install_transaction::prepare_cache_directory(&cache)?;
    let live_directory = live_dir(home);
    fs::create_dir_all(&live_directory)
        .with_context(|| format!("creating {}", live_directory.display()))?;
    fs::set_permissions(&live_directory, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("securing {}", live_directory.display()))?;
    let metadata = fs::symlink_metadata(&live_directory)?;
    ensure!(
        metadata.is_dir() && metadata.uid() == fs::metadata(home)?.uid(),
        "unsafe Brain live directory"
    );
    Ok(live_directory)
}
