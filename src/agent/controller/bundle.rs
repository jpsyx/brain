//! Process-owned private launch snapshot bundles under `WorkspacePaths::launches_dir()`.

mod cleanup;
mod fd;
pub(crate) mod grant;
pub(crate) mod owner;

use std::{
    ffi::{OsStr, OsString},
    fs,
    os::{
        fd::AsRawFd as _,
        unix::{ffi::OsStrExt as _, fs::DirBuilderExt as _},
    },
    path::{Path, PathBuf},
};

use nix::{
    dir::Dir,
    errno::Errno,
    fcntl::{OFlag, open, openat},
    sys::stat::{Mode, fchmod, fstat, mkdirat},
};
use uuid::Uuid;

use crate::agent::AgentError;
use cleanup::{remove_bundle_safely, remove_bundle_safely_at};
use fd::{
    DirIdentity, OwnedFd, OwnedLockedFd, current_euid, dir_flags, fstat_owned_dir,
    is_regular_mode, write_private_file_in_dir,
};
use grant::BundleGrantTarget;
use owner::{
    OWNER_LEASE_NAME, OWNER_SCHEMA_VERSION, OwnerRecord, SpawnState, try_claim_for_reap_at,
    write_owner_record_in_dir, write_owner_record_verified,
};

pub(super) const LIFECYCLE_SUBDIR: &str = "lifecycle";

/// One private per-launch snapshot directory with exclusive kernel ownership
/// and pinned `(dev, ino, uid)` identities.
pub(crate) struct LaunchBundle {
    root: PathBuf,
    lifecycle_dir: PathBuf,
    bundle_id: DirIdentity,
    lifecycle_id: DirIdentity,
    record: OwnerRecord,
    owner_lock_id: String,
    state_db: Option<PathBuf>,
    _owner_lock: OwnedLockedFd,
    cleanup_pending: bool,
    pub(super) binding_capture: Option<super::issued::BindingCapture>,
}

impl LaunchBundle {
    /// Allocate a fresh `0700` launch bundle under `launches_dir` and copy the
    /// verified `(filename, bytes)` entries into `lifecycle/` as `0600` files.
    pub(crate) fn create(
        launches_dir: &Path,
        lifecycle_files: &[(&str, &[u8])],
    ) -> Result<Self, AgentError> {
        let launches_fd = ensure_private_launches_dir(launches_dir)?;
        let launch_nonce = Uuid::new_v4().to_string();
        let root = launches_dir.join(&launch_nonce);

        mkdirat(
            Some(launches_fd.raw()),
            Path::new(&launch_nonce),
            Mode::from_bits_truncate(0o700),
        )
        .map_err(|error| AgentError::Frontend(format!("create private bundle dir: {error}")))?;

        let bundle_dir_fd = openat(
            Some(launches_fd.raw()),
            Path::new(&launch_nonce),
            dir_flags(),
            Mode::empty(),
        )
        .map(OwnedFd::from_raw)
        .map_err(|error| AgentError::Frontend(format!("open private bundle dir: {error}")))?;
        let bundle_id = fstat_owned_dir(bundle_dir_fd.raw(), "launch bundle root")?;
        if let Err(error) = fchmod(bundle_dir_fd.raw(), Mode::from_bits_truncate(0o700)) {
            let _ = remove_bundle_safely(&root, bundle_id);
            return Err(AgentError::Frontend(format!(
                "chmod private bundle dir: {error}"
            )));
        }

        let lifecycle_dir = root.join(LIFECYCLE_SUBDIR);
        if let Err(error) = mkdirat(
            Some(bundle_dir_fd.raw()),
            Path::new(LIFECYCLE_SUBDIR),
            Mode::from_bits_truncate(0o700),
        ) {
            let _ = remove_bundle_safely(&root, bundle_id);
            return Err(AgentError::Frontend(format!(
                "create private lifecycle dir: {error}"
            )));
        }
        let lifecycle_dir_fd = match openat(
            Some(bundle_dir_fd.raw()),
            Path::new(LIFECYCLE_SUBDIR),
            dir_flags(),
            Mode::empty(),
        ) {
            Ok(raw) => OwnedFd::from_raw(raw),
            Err(error) => {
                let _ = remove_bundle_safely(&root, bundle_id);
                return Err(AgentError::Frontend(format!(
                    "open private lifecycle dir: {error}"
                )));
            }
        };
        let lifecycle_id = match fstat_owned_dir(lifecycle_dir_fd.raw(), "launch lifecycle dir") {
            Ok(id) => id,
            Err(error) => {
                let _ = remove_bundle_safely(&root, bundle_id);
                return Err(error);
            }
        };
        if let Err(error) = fchmod(lifecycle_dir_fd.raw(), Mode::from_bits_truncate(0o700)) {
            let _ = remove_bundle_safely(&root, bundle_id);
            return Err(AgentError::Frontend(format!(
                "chmod private lifecycle dir: {error}"
            )));
        }

        let lock_flags = OFlag::O_RDWR
            | OFlag::O_CREAT
            | OFlag::O_EXCL
            | OFlag::O_NOFOLLOW
            | OFlag::O_CLOEXEC;
        let lock_fd = match openat(
            Some(bundle_dir_fd.raw()),
            Path::new(OWNER_LEASE_NAME),
            lock_flags,
            Mode::from_bits_truncate(0o600),
        ) {
            Ok(raw) => OwnedFd::from_raw(raw),
            Err(error) => {
                let _ = remove_bundle_safely(&root, bundle_id);
                return Err(AgentError::Frontend(format!(
                    "create launch owner lock: {error}"
                )));
            }
        };
        if let Err(error) = fchmod(lock_fd.raw(), Mode::from_bits_truncate(0o600)) {
            drop(lock_fd);
            let _ = remove_bundle_safely(&root, bundle_id);
            return Err(AgentError::Frontend(format!(
                "chmod launch owner lock: {error}"
            )));
        }
        // Wait rather than fail: another launch's reaper can take this lock between
        // its creation and here. It releases at once, finding no owner record.
        let owner_lock = match OwnedLockedFd::lock_exclusive(lock_fd) {
            Ok(locked) => locked,
            Err((_fd, error)) => {
                let _ = remove_bundle_safely(&root, bundle_id);
                return Err(AgentError::Frontend(format!(
                    "lock launch bundle: {error}"
                )));
            }
        };
        let lock_stat = match fstat(owner_lock.raw()) {
            Ok(stat) => stat,
            Err(error) => {
                drop(owner_lock);
                let _ = remove_bundle_safely(&root, bundle_id);
                return Err(AgentError::Frontend(format!(
                    "inspect launch owner lock: {error}"
                )));
            }
        };
        let lock_dev = match u64::try_from(lock_stat.st_dev) {
            Ok(dev) if is_regular_mode(lock_stat.st_mode) && lock_stat.st_uid == current_euid() => {
                dev
            }
            _ => {
                drop(owner_lock);
                let _ = remove_bundle_safely(&root, bundle_id);
                return Err(AgentError::Frontend(
                    "untrusted launch owner lock metadata".to_owned(),
                ));
            }
        };
        let owner_lock_id = format!("{lock_dev}:{}", lock_stat.st_ino);

        let record = OwnerRecord {
            schema_version: OWNER_SCHEMA_VERSION,
            launch_nonce,
            owner_pid: std::process::id(),
            owner_start_secs: None,
            spawn: SpawnState::Preparing,
        };
        if let Err(error) = write_owner_record_in_dir(&root, &bundle_dir_fd, &record) {
            drop(owner_lock);
            let _ = remove_bundle_safely(&root, bundle_id);
            return Err(error);
        }

        for &(name, bytes) in lifecycle_files {
            if let Err(error) = write_private_file_in_dir(
                &lifecycle_dir,
                &lifecycle_dir_fd,
                name,
                bytes,
                false,
                "private bundle file",
            ) {
                drop(owner_lock);
                let _ = remove_bundle_safely(&root, bundle_id);
                return Err(error);
            }
        }

        Ok(Self {
            root,
            lifecycle_dir,
            bundle_id,
            lifecycle_id,
            record,
            owner_lock_id,
            state_db: None,
            _owner_lock: owner_lock,
            cleanup_pending: false,
            binding_capture: None,
        })
    }

    #[must_use]
    pub(crate) fn owner_lock_id(&self) -> &str {
        &self.owner_lock_id
    }

    #[must_use]
    pub(crate) const fn is_cleanup_pending(&self) -> bool {
        self.cleanup_pending
    }

    pub(crate) const fn mark_cleanup_pending(&mut self) {
        self.cleanup_pending = true;
    }

    #[must_use]
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub(crate) fn lifecycle_dir(&self) -> &Path {
        &self.lifecycle_dir
    }

    pub(crate) fn launch_nonce(&self) -> &str {
        &self.record.launch_nonce
    }

    #[cfg(test)]
    const fn bundle_id(&self) -> DirIdentity {
        self.bundle_id
    }

    fn grant_target(&self) -> BundleGrantTarget<'_> {
        BundleGrantTarget {
            bundle_root: &self.root,
            bundle_id: self.bundle_id,
            lifecycle_id: self.lifecycle_id,
        }
    }

    /// Write the private `0600` per-launch grant inside `lifecycle/grant.json`,
    /// serialized under `state_db`'s SQLite `BEGIN IMMEDIATE` write lock when present.
    pub(crate) fn write_grant(
        &mut self,
        state_db: Option<&Path>,
        grant: &grant::LaunchGrant,
    ) -> Result<(), AgentError> {
        self.state_db = state_db.map(Path::to_path_buf);
        grant::write_grant_serialized(state_db, &self.grant_target(), grant)
    }

    /// Atomically unlink `lifecycle/grant.json` inside `state_db`'s SQLite
    /// `BEGIN IMMEDIATE` boundary before bundle cleanup or reuse.
    pub(crate) fn revoke_grant(&self) -> Result<(), AgentError> {
        grant::revoke_grant_serialized(self.state_db.as_deref(), &self.grant_target())?;
        if let Some(capture) = &self.binding_capture {
            capture.capture();
        }
        Ok(())
    }

    /// Record entry into the uncertain spawn window before calling `transport.spawn`.
    pub(crate) fn mark_spawning(&mut self) -> Result<(), AgentError> {
        self.record.spawn = SpawnState::Spawning;
        if !write_owner_record_verified(&self.root, self.bundle_id, &self.record)? {
            return Err(AgentError::Frontend(
                "launch bundle disappeared before spawn".to_owned(),
            ));
        }
        Ok(())
    }

    /// Record the spawned child's PID after `transport.spawn` succeeds.
    pub(crate) fn mark_spawned(&mut self, child_pid: Option<u32>) -> Result<(), AgentError> {
        self.record.spawn = SpawnState::Spawned {
            child_pid,
            child_start_secs: None,
        };
        if !write_owner_record_verified(&self.root, self.bundle_id, &self.record)? {
            return Err(AgentError::Frontend(
                "launch bundle disappeared after spawn".to_owned(),
            ));
        }
        Ok(())
    }

    /// Revoke the grant, mark the child as confirmed exited, and remove the
    /// bundle safely. On any failure, returns `Err((self, error))` so the caller
    /// retains `owner.lock` and cleanup ownership.
    pub(crate) fn confirm_exit_and_cleanup(mut self) -> Result<(), Box<(Self, AgentError)>> {
        if let Err(error) = self.revoke_grant() {
            return Err(Box::new((self, error)));
        }
        self.record.spawn = SpawnState::Exited;
        match write_owner_record_verified(&self.root, self.bundle_id, &self.record) {
            Ok(true) => {}
            // Externally removed bundle_root converges cleanly (PROD-N1).
            Ok(false) => return Ok(()),
            Err(error) => return Err(Box::new((self, error))),
        }
        if let Err(error) = remove_bundle_safely(&self.root, self.bundle_id) {
            return Err(Box::new((self, error)));
        }
        Ok(())
    }

    /// Clean up a bundle that never entered spawn (e.g., pre-spawn failure/cancel).
    pub(crate) fn cleanup_before_spawn(self) -> Result<(), AgentError> {
        let _ = self.revoke_grant();
        remove_bundle_safely(&self.root, self.bundle_id)
    }
}

/// Conservatively reap stale launch bundles under `launches_dir` whose owner
/// lock is free and whose owner and child processes are both confirmed `Gone`.
pub(crate) fn reap_stale_bundles(launches_dir: &Path) -> usize {
    let Ok(mut dir) = Dir::open(launches_dir, dir_flags(), Mode::empty()) else {
        return 0;
    };
    if fstat_owned_dir(dir.as_raw_fd(), "launches directory").is_err() {
        return 0;
    }
    let mut names: Vec<OsString> = Vec::new();
    for entry in dir.iter().flatten() {
        let bytes = entry.file_name().to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        names.push(OsStr::from_bytes(bytes).to_os_string());
    }
    let launches_fd = dir.as_raw_fd();
    let mut reaped = 0_usize;
    for name in &names {
        if let Some(claimed) = try_claim_for_reap_at(launches_fd, name)
            && remove_bundle_safely_at(launches_fd, name, claimed.bundle_id).is_ok()
        {
            reaped += 1;
        }
    }
    reaped
}

fn ensure_private_launches_dir(path: &Path) -> Result<OwnedFd, AgentError> {
    match open(path, dir_flags(), Mode::empty()) {
        Ok(raw) => {
            let fd = OwnedFd::from_raw(raw);
            let _ = fstat_owned_dir(fd.raw(), "launches directory")?;
            let _ = fchmod(fd.raw(), Mode::from_bits_truncate(0o700));
            Ok(fd)
        }
        Err(Errno::ENOENT) => {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true).mode(0o700);
            builder
                .create(path)
                .map_err(|err| AgentError::Frontend(format!("create launches directory: {err}")))?;
            let fd = open(path, dir_flags(), Mode::empty())
                .map(OwnedFd::from_raw)
                .map_err(|error| {
                    AgentError::Frontend(format!("open launches directory: {error}"))
                })?;
            let _ = fstat_owned_dir(fd.raw(), "launches directory")?;
            let _ = fchmod(fd.raw(), Mode::from_bits_truncate(0o700));
            Ok(fd)
        }
        Err(Errno::ELOOP | Errno::ENOTDIR) => Err(AgentError::Frontend(
            "launch cache directory is not a regular directory".to_owned(),
        )),
        Err(error) => Err(AgentError::Frontend(format!(
            "inspect launches directory: {error}"
        ))),
    }
}

#[cfg(test)]
mod cleanup_tests;
#[cfg(test)]
mod tests;
