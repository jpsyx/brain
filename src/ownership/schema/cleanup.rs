//! Cleanup helpers for earlier boots and ownership downgrade removal.

use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use super::RecordError;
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
pub fn is_present(home: &Path) -> Result<bool, RecordError> {
    Ok(exists(&ownership_dir(home)).map_err(|_| RecordError::Lost)?
        || exists(&witness::witness_dir(home)).map_err(|_| RecordError::Lost)?)
}

/// Hold the witness lock across the hook restore. An unusable lock must
/// refuse a downgrade while all workspaces still have their current hooks.
pub(crate) struct Removal<'a> {
    home: &'a Path,
    boot_id: &'a str,
    writer: Option<witness::Writer>,
}

impl<'a> Removal<'a> {
    pub(crate) fn lock_existing(
        home: &'a Path,
        boot_id: &'a str,
    ) -> Result<Option<Self>, RecordError> {
        if !exists(&witness::witness_dir(home))? {
            return Ok(None);
        }
        Ok(witness::Writer::lock_existing(home)?.map(|writer| Self {
            home,
            boot_id,
            writer: Some(writer),
        }))
    }

    pub(crate) fn prepare(home: &'a Path, boot_id: &'a str) -> Result<Self, RecordError> {
        let writer = exists(&witness::witness_dir(home))?
            .then(|| witness::Writer::lock(home))
            .transpose()?;
        Ok(Self {
            home,
            boot_id,
            writer,
        })
    }

    pub(crate) fn finish(self) -> std::io::Result<()> {
        // A crash after deleting the record but before removing its note
        // must leave a resumable removal, not a false report of a lost record.
        if let Some(writer) = &self.writer {
            writer.write(self.boot_id, None)?;
        }
        for directory in [ownership_dir(self.home), witness::witness_dir(self.home)] {
            match fs::remove_dir_all(directory) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }
}

/// Delete everything, for a Brain that keeps no record. Only without a running TUI.
pub fn remove_all(home: &Path, boot_id: &str) -> std::io::Result<()> {
    Removal::prepare(home, boot_id)
        .map_err(std::io::Error::other)?
        .finish()
}
