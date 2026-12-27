//! Paths and filesystem safety checks shared by the ownership record and witness.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
use std::path::{Path, PathBuf};

use super::error::RecordError;

#[must_use]
pub fn ownership_dir(home: &Path) -> PathBuf {
    home.join(".cache/brain/ownership")
}

#[must_use]
pub fn record_path(home: &Path, boot_id: &str) -> PathBuf {
    ownership_dir(home).join(format!("{boot_id}.db"))
}

pub(in crate::ownership) fn create_private_dir(
    directory: &Path,
    detail: &str,
) -> Result<(), RecordError> {
    if let Some(parent) = directory.parent() {
        fs::create_dir_all(parent).map_err(|error| classify_path_error(&error, detail))?;
    }
    match DirBuilder::new().mode(0o700).create(directory) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(classify_path_error(&error, detail)),
    }
}

pub(in crate::ownership) fn classify_path_error(
    error: &std::io::Error,
    detail: &str,
) -> RecordError {
    let is_unsafe = matches!(
        error.kind(),
        std::io::ErrorKind::AlreadyExists
            | std::io::ErrorKind::IsADirectory
            | std::io::ErrorKind::NotADirectory
            | std::io::ErrorKind::PermissionDenied
    ) || matches!(
        error.raw_os_error(),
        Some(nix::libc::ELOOP | nix::libc::ENXIO)
    );
    if is_unsafe {
        RecordError::Damaged(format!("{detail}: {error}"))
    } else {
        RecordError::Unavailable(error.to_string())
    }
}

/// Whether anything is at `path`, a dangling link included.
pub(super) fn exists(path: &Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        found => found.map(|_| true),
    }
}

/// Whether a record entry exists at this boot's path, rejecting an unsafe
/// ownership directory as `Damaged` instead of `Unavailable`.
pub(super) fn record_exists(home: &Path, boot_id: &str) -> Result<bool, RecordError> {
    let directory = ownership_dir(home);
    match fs::symlink_metadata(&directory) {
        Ok(found) if found.is_dir() && found.uid() == nix::unistd::geteuid().as_raw() => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Ok(_) => {
            return Err(RecordError::Damaged(
                "unsafe ownership directory".to_owned(),
            ));
        }
        Err(error) => {
            return Err(classify_path_error(&error, "unsafe ownership directory"));
        }
    }
    match fs::symlink_metadata(record_path(home, boot_id)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(classify_path_error(&error, "unsafe ownership directory")),
    }
}

pub(in crate::ownership) fn verify_directory(
    directory: &Path,
    require_private_mode: bool,
    detail: &str,
) -> Result<(), RecordError> {
    let found =
        fs::symlink_metadata(directory).map_err(|error| classify_path_error(&error, detail))?;
    let mode_ok = !require_private_mode || found.mode() & 0o777 == 0o700;
    if found.is_dir() && found.uid() == nix::unistd::geteuid().as_raw() && mode_ok {
        return Ok(());
    }
    Err(RecordError::Damaged(detail.to_owned()))
}
