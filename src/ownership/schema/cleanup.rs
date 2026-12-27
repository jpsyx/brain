//! Cleanup helpers for earlier boots and ownership downgrade removal.

use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use super::fs::{exists, ownership_dir};
use crate::ownership::witness;

/// Delete what earlier boots left. Nothing they name can still run. Several
/// TUIs may do this at once.
pub fn remove_earlier_boots(home: &Path, boot_id: &str) -> std::io::Result<()> {
    let euid = nix::unistd::geteuid().as_raw();
    for directory in [ownership_dir(home), witness::witness_dir(home)] {
        let found = match fs::symlink_metadata(&directory) {
            Ok(found) => found,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if !found.is_dir() || found.uid() != euid {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "unsafe ownership directory",
            ));
        }
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.trim_start_matches('.').starts_with(boot_id) || witness::is_lock(&name) {
                continue;
            }
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let removed = if file_type.is_dir() {
                fs::remove_dir_all(entry.path())
            } else {
                fs::remove_file(entry.path())
            };
            match removed {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
    }
    Ok(())
}

/// Whether this computer keeps anything about ownership, or did.
#[must_use]
pub fn is_present(home: &Path) -> bool {
    fs::symlink_metadata(ownership_dir(home)).is_ok()
        || fs::symlink_metadata(witness::witness_dir(home)).is_ok()
}

/// Delete everything, for a Brain that keeps no record. Interrupted, it leaves
/// a computer that never had one. Only without a running TUI.
pub fn remove_all(home: &Path, boot_id: &str) -> std::io::Result<()> {
    let witnesses = witness::witness_dir(home);
    if exists(&witnesses)? {
        witness::Writer::lock(home)
            .map_err(std::io::Error::other)?
            .write(boot_id, None)?;
    }
    for directory in [ownership_dir(home), witnesses] {
        match fs::remove_dir_all(directory) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}
