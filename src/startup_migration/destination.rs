//! Filesystem checks shared by mandatory migration writes.

#[cfg(target_os = "macos")]
mod inheritance;

use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use anyhow::{Context as _, Result, ensure};
use nix::unistd::{AccessFlags, access};

// Darwin's extended access checks (sys/unistd.h) include flags and ACLs.
#[cfg(target_os = "macos")]
const DELETE_OK: AccessFlags = AccessFlags::from_bits_retain(1 << 12);

pub(super) fn verify_replacement(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        verify_create_and_remove(path, inheritance::FileUse::Published)
            .with_context(|| format!("cannot install managed file {}", path.display()))
    }
    #[cfg(not(target_os = "macos"))]
    verify_parent_for_write(path)
}

/// Recovery creates an empty file exclusively and removes it after settlement.
pub(super) fn verify_guard_request(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        verify_create_and_remove(path, inheritance::FileUse::GuardStop)
    }
    #[cfg(not(target_os = "macos"))]
    verify_parent_for_write(path)
}

pub(super) fn verify_recovery_journal(path: &Path) -> Result<()> {
    // SQLite may reuse a journal before deleting it and creating the next one.
    match fs::symlink_metadata(path) {
        Ok(found) => {
            ensure!(
                found.is_file()
                    && found.nlink() == 1
                    && found.uid() == nix::unistd::geteuid().as_raw(),
                "unsafe ownership recovery journal"
            );
            access(path, AccessFlags::R_OK | AccessFlags::W_OK)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    verify_replacement(path)
}

#[cfg(target_os = "macos")]
pub(super) fn verify_creation(note: &Path, lock: &Path, record: &Path) -> Result<()> {
    let usage = if lock.try_exists()? {
        inheritance::FileUse::Published
    } else {
        inheritance::FileUse::WitnessAndLock
    };
    verify_create_and_remove(note, usage)?;
    // The database and its rollback journal are siblings with the same ACL.
    verify_create_and_remove(record, inheritance::FileUse::Database)
}

#[cfg(target_os = "macos")]
fn verify_create_and_remove(path: &Path, usage: inheritance::FileUse) -> Result<()> {
    use nix::sys::stat::{FileFlag, lstat};

    const ADD_FILE: AccessFlags = AccessFlags::from_bits_retain(1 << 10);
    const RMFILE_OK: AccessFlags = AccessFlags::from_bits_retain(1 << 14);
    const ADD_DIRECTORY: AccessFlags = AccessFlags::from_bits_retain(1 << 13);

    // A new sibling's permissions cannot authorize removal of the old target.
    if path.try_exists()? {
        access(path, DELETE_OK)?;
    }
    let parent = existing_parent(path)?;
    let missing = path.strip_prefix(parent)?.components().skip(1).count();
    access(parent, AccessFlags::X_OK)?;
    // W_OK would require permission to add both files and subdirectories.
    let create = if missing == 0 {
        ADD_FILE
    } else {
        ADD_DIRECTORY
    };
    access(parent, create)?;
    let file_grant = inheritance::verify(parent, missing, usage)?;
    if missing == 0
        && let Err(error) = access(parent, RMFILE_OK)
    {
        // A file grant can supersede a parent ACL denial, never a file flag.
        let protected = FileFlag::UF_IMMUTABLE
            | FileFlag::SF_IMMUTABLE
            | FileFlag::UF_APPEND
            | FileFlag::SF_APPEND;
        if !file_grant
            || error != nix::errno::Errno::EACCES
            || FileFlag::from_bits_retain(lstat(parent)?.st_flags).intersects(protected)
        {
            return Err(error.into());
        }
    }
    Ok(())
}

/// Replacement creates a sibling and renames it. Check the nearest existing
/// directory without creating anything, including when the parent is missing.
pub(super) fn verify_parent_for_write(path: &Path) -> Result<()> {
    access(
        existing_parent(path)?,
        AccessFlags::W_OK | AccessFlags::X_OK,
    )
    .with_context(|| format!("cannot install managed file {}", path.display()))
}

fn existing_parent(path: &Path) -> Result<&Path> {
    for parent in path.ancestors().skip(1) {
        match fs::symlink_metadata(parent) {
            Ok(meta) => ensure!(
                meta.is_dir(),
                "invalid destination directory {}",
                parent.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        }
        return Ok(parent);
    }
    anyhow::bail!("missing parent directory for {}", path.display())
}

/// Check every directory entry that remove_dir_all would remove, including
/// earlier boots and guard files. Never probe a link's target.
pub(super) fn verify_removal_tree(directory: &Path) -> Result<()> {
    match fs::symlink_metadata(directory) {
        Ok(meta) => ensure!(meta.is_dir(), "invalid ownership directory"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    for entry in walkdir::WalkDir::new(directory).follow_root_links(false) {
        let entry = entry?;
        ensure!(
            !entry.file_type().is_symlink(),
            "unexpected link in ownership directory"
        );
        #[cfg(target_os = "macos")]
        access(entry.path(), DELETE_OK)?;
        #[cfg(not(target_os = "macos"))]
        verify_parent_for_write(entry.path())?;
    }
    Ok(())
}
