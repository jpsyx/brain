//! Process-owned private launch snapshot bundles under `WorkspacePaths::launches_dir()`.

pub(crate) mod grant;
pub(crate) mod owner;

use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write as _},
    os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use fs2::FileExt as _;
use uuid::Uuid;

use crate::agent::AgentError;
use owner::{
    OWNER_LEASE_NAME, OWNER_RECORD_FILE, OWNER_RECORD_TMP, OWNER_SCHEMA_VERSION, OwnerRecord,
    SpawnState, try_claim_for_reap, write_owner_record_atomic,
};

const LIFECYCLE_SUBDIR: &str = "lifecycle";
const RECOGNIZED_SUBDIRS: [&str; 5] = [LIFECYCLE_SUBDIR, "claude", "codex", "opencode", "pi"];
const RECOGNIZED_FILES: [&str; 3] = [OWNER_LEASE_NAME, OWNER_RECORD_FILE, OWNER_RECORD_TMP];
const CLEANUP_RETRY_ATTEMPTS: usize = 12;
const CLEANUP_RETRY_DELAY: Duration = Duration::from_millis(25);

/// One private per-launch snapshot directory with exclusive kernel ownership.
pub(crate) struct LaunchBundle {
    root: PathBuf,
    lifecycle_dir: PathBuf,
    record: OwnerRecord,
    owner_lock_id: String,
    state_db: Option<PathBuf>,
    _owner_lock: File,
    cleanup_pending: bool,
}

impl LaunchBundle {
    /// Allocate a fresh `0700` launch bundle under `launches_dir` and copy the
    /// verified `(filename, bytes)` entries into `lifecycle/` as `0600` files.
    pub(crate) fn create(
        launches_dir: &Path,
        lifecycle_files: &[(&str, &[u8])],
    ) -> Result<Self, AgentError> {
        ensure_private_dir(launches_dir)?;
        let launch_nonce = Uuid::new_v4().to_string();
        let root = launches_dir.join(&launch_nonce);
        create_exclusive_dir(&root)?;
        let lifecycle_dir = root.join(LIFECYCLE_SUBDIR);
        if let Err(error) = create_exclusive_dir(&lifecycle_dir) {
            let _ = remove_bundle_safely(&root);
            return Err(error);
        }

        let lock_path = root.join(OWNER_LEASE_NAME);
        let owner_lock = match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags((nix::fcntl::OFlag::O_NOFOLLOW | nix::fcntl::OFlag::O_CLOEXEC).bits())
            .open(&lock_path)
        {
            Ok(file) => file,
            Err(error) => {
                let _ = remove_bundle_safely(&root);
                return Err(AgentError::Frontend(format!(
                    "create launch owner lock: {error}"
                )));
            }
        };
        if let Err(error) = owner_lock.try_lock_exclusive() {
            let _ = remove_bundle_safely(&root);
            return Err(AgentError::Frontend(format!(
                "lock launch bundle: {error}"
            )));
        }
        let owner_lock_meta = match owner_lock.metadata() {
            Ok(meta) => meta,
            Err(error) => {
                let _ = remove_bundle_safely(&root);
                return Err(AgentError::Frontend(format!(
                    "inspect launch owner lock: {error}"
                )));
            }
        };
        let owner_lock_id = format!("{}:{}", owner_lock_meta.dev(), owner_lock_meta.ino());

        let record = OwnerRecord {
            schema_version: OWNER_SCHEMA_VERSION,
            launch_nonce,
            owner_pid: std::process::id(),
            owner_start_secs: None,
            spawn: SpawnState::Preparing,
        };
        if let Err(error) = write_owner_record_atomic(&root, &record) {
            let _ = remove_bundle_safely(&root);
            return Err(error);
        }

        for &(name, bytes) in lifecycle_files {
            if let Err(error) = write_private_file(&lifecycle_dir, name, bytes) {
                let _ = remove_bundle_safely(&root);
                return Err(error);
            }
        }

        Ok(Self {
            root,
            lifecycle_dir,
            record,
            owner_lock_id,
            state_db: None,
            _owner_lock: owner_lock,
            cleanup_pending: false,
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

    /// Write the private `0600` per-launch grant inside `lifecycle/grant.json`,
    /// serialized under `state_db`'s SQLite `BEGIN IMMEDIATE` write lock when present.
    pub(crate) fn write_grant(
        &mut self,
        state_db: Option<&Path>,
        grant: &grant::LaunchGrant,
    ) -> Result<(), AgentError> {
        self.state_db = state_db.map(Path::to_path_buf);
        grant::write_grant_serialized(state_db, &self.lifecycle_dir, grant)
    }

    /// Atomically unlink `lifecycle/grant.json` inside `state_db`'s SQLite
    /// `BEGIN IMMEDIATE` boundary before bundle cleanup or reuse.
    pub(crate) fn revoke_grant(&self) -> Result<(), AgentError> {
        grant::revoke_grant_serialized(self.state_db.as_deref(), &self.lifecycle_dir)
    }

    /// Record entry into the uncertain spawn window before calling `transport.spawn`.
    pub(crate) fn mark_spawning(&mut self) -> Result<(), AgentError> {
        self.record.spawn = SpawnState::Spawning;
        write_owner_record_atomic(&self.root, &self.record)
    }

    /// Record the spawned child's PID after `transport.spawn` succeeds.
    pub(crate) fn mark_spawned(&mut self, child_pid: Option<u32>) -> Result<(), AgentError> {
        self.record.spawn = SpawnState::Spawned {
            child_pid,
            child_start_secs: None,
        };
        write_owner_record_atomic(&self.root, &self.record)
    }

    /// Revoke the grant, mark the child as confirmed exited, and remove the
    /// bundle safely. On any failure, returns `Err((self, error))` so the caller
    /// retains `owner.lock` and cleanup ownership.
    pub(crate) fn confirm_exit_and_cleanup(mut self) -> Result<(), Box<(Self, AgentError)>> {
        if let Err(error) = self.revoke_grant() {
            return Err(Box::new((self, error)));
        }
        self.record.spawn = SpawnState::Exited;
        if let Err(error) = write_owner_record_atomic(&self.root, &self.record) {
            return Err(Box::new((self, error)));
        }
        if let Err(error) = remove_bundle_safely(&self.root) {
            return Err(Box::new((self, error)));
        }
        Ok(())
    }

    /// Clean up a bundle that never entered spawn (e.g., pre-spawn failure/cancel).
    pub(crate) fn cleanup_before_spawn(self) -> Result<(), AgentError> {
        let _ = self.revoke_grant();
        remove_bundle_safely(&self.root)
    }
}

/// Conservatively reap stale launch bundles under `launches_dir` whose owner
/// lock is free and whose owner and child processes are both confirmed `Gone`.
pub(crate) fn reap_stale_bundles(launches_dir: &Path) -> usize {
    let Ok(meta) = fs::symlink_metadata(launches_dir) else {
        return 0;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(launches_dir) else {
        return 0;
    };
    let mut reaped = 0_usize;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(entry_meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !entry_meta.is_dir() || entry_meta.file_type().is_symlink() {
            continue;
        }
        if let Some(_lock) = try_claim_for_reap(&path)
            && remove_bundle_safely(&path).is_ok()
        {
            reaped += 1;
        }
    }
    reaped
}

fn ensure_private_dir(path: &Path) -> Result<(), AgentError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(AgentError::Frontend(
                    "launch cache directory is not a regular directory".to_owned(),
                ));
            }
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true).mode(0o700);
            builder
                .create(path)
                .map_err(|err| AgentError::Frontend(format!("create launches directory: {err}")))?;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
            Ok(())
        }
        Err(error) => Err(AgentError::Frontend(format!(
            "inspect launches directory: {error}"
        ))),
    }
}

fn create_exclusive_dir(path: &Path) -> Result<(), AgentError> {
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700);
    builder
        .create(path)
        .map_err(|error| AgentError::Frontend(format!("create private bundle dir: {error}")))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| AgentError::Frontend(format!("chmod private bundle dir: {error}")))
}

fn write_private_file(dir: &Path, filename: &str, bytes: &[u8]) -> Result<(), AgentError> {
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename == "."
        || filename == ".."
    {
        return Err(AgentError::Frontend(
            "invalid filename for private launch bundle".to_owned(),
        ));
    }
    let path = dir.join(filename);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags((nix::fcntl::OFlag::O_NOFOLLOW | nix::fcntl::OFlag::O_CLOEXEC).bits())
        .open(&path)
        .map_err(|error| AgentError::Frontend(format!("create private bundle file: {error}")))?;
    file.write_all(bytes)
        .map_err(|error| AgentError::Frontend(format!("write private bundle file: {error}")))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
        .map_err(|error| AgentError::Frontend(format!("chmod private bundle file: {error}")))
}

/// Remove ONLY recognized bundle entries without ever descending into symlinks.
///
/// Retries boundedly on `DirectoryNotEmpty` ONLY when every remaining top-level
/// entry is a recognized bundle subdirectory or file (for example when a dying
/// child or hook finishes writing inside `claude/` or `lifecycle/` during
/// teardown). Unrecognized top-level entries fail closed immediately.
fn remove_bundle_safely(bundle_root: &Path) -> Result<(), AgentError> {
    let meta = match fs::symlink_metadata(bundle_root) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(AgentError::Frontend(format!(
                "inspect bundle for cleanup: {error}"
            )));
        }
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(AgentError::Frontend(
            "refusing to clean up non-directory bundle path".to_owned(),
        ));
    }

    for attempt in 0..CLEANUP_RETRY_ATTEMPTS {
        sweep_recognized_entries(bundle_root);
        match fs::remove_dir(bundle_root) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error)
                if attempt + 1 < CLEANUP_RETRY_ATTEMPTS
                    && is_directory_not_empty(&error)
                    && bundle_has_only_recognized_entries(bundle_root) =>
            {
                thread::sleep(CLEANUP_RETRY_DELAY);
            }
            Err(error) => {
                return Err(AgentError::Frontend(format!(
                    "remove launch bundle dir: {error}"
                )));
            }
        }
    }

    Err(AgentError::Frontend(
        "remove launch bundle dir: retries exhausted".to_owned(),
    ))
}

fn sweep_recognized_entries(bundle_root: &Path) {
    for subdir_name in RECOGNIZED_SUBDIRS {
        let sub = bundle_root.join(subdir_name);
        let Ok(sub_meta) = fs::symlink_metadata(&sub) else {
            continue;
        };
        if sub_meta.file_type().is_symlink() || sub_meta.is_file() {
            // Unlink symlink as a link; never descend into its target.
            let _ = fs::remove_file(&sub);
        } else if sub_meta.is_dir() {
            remove_flat_recognized_dir(&sub);
        }
    }

    for file_name in RECOGNIZED_FILES {
        let path = bundle_root.join(file_name);
        if fs::symlink_metadata(&path).is_ok() {
            let _ = fs::remove_file(&path);
        }
    }
}

fn is_directory_not_empty(error: &std::io::Error) -> bool {
    error.kind() == ErrorKind::DirectoryNotEmpty || error.raw_os_error() == Some(nix::libc::ENOTEMPTY)
}

fn is_recognized_top_level_entry(name: &OsStr) -> bool {
    name.to_str().is_some_and(|text| {
        RECOGNIZED_SUBDIRS.contains(&text) || RECOGNIZED_FILES.contains(&text)
    })
}

fn bundle_has_only_recognized_entries(bundle_root: &Path) -> bool {
    let Ok(entries) = fs::read_dir(bundle_root) else {
        return false;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        if !is_recognized_top_level_entry(&entry.file_name()) {
            return false;
        }
    }
    true
}

fn remove_flat_recognized_dir(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Ok(meta) = fs::symlink_metadata(&path) {
                if meta.file_type().is_symlink() || meta.is_file() {
                    let _ = fs::remove_file(&path);
                } else if meta.is_dir() {
                    remove_flat_recognized_dir(&path);
                }
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

#[cfg(test)]
mod tests;
