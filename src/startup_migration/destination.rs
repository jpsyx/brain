//! Filesystem checks shared by mandatory migration writes.

#[cfg(target_os = "macos")]
mod inheritance;

use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result, ensure};
use nix::unistd::{AccessFlags, access};

// Darwin's extended access checks (sys/unistd.h) include flags and ACLs.
#[cfg(target_os = "macos")]
const DELETE_OK: AccessFlags = AccessFlags::from_bits_retain(1 << 12);

pub(super) fn verify_replacement(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        verify_rename(path)
            .with_context(|| format!("cannot install managed file {}", path.display()))
    }
    #[cfg(not(target_os = "macos"))]
    verify_parent_for_write(path)
}

#[cfg(target_os = "macos")]
fn verify_rename(path: &Path) -> Result<()> {
    // Rename removes the old target and the temporary sibling's directory entry.
    const RMFILE_OK: AccessFlags = AccessFlags::from_bits_retain(1 << 14);
    const ADD_DIRECTORY: AccessFlags = AccessFlags::from_bits_retain(1 << 13);

    if path.try_exists()? {
        access(path, DELETE_OK)?;
    }
    let parent = writable_parent(path)?;
    let missing = path.strip_prefix(parent)?.components().skip(1).count();
    if missing == 0 {
        access(parent, RMFILE_OK)?;
    } else {
        access(parent, ADD_DIRECTORY)?;
    }
    inheritance::verify(parent, missing)
}

/// Replacement creates a sibling and renames it. Check the nearest existing
/// directory without creating anything, including when the parent is missing.
pub(super) fn verify_parent_for_write(path: &Path) -> Result<()> {
    writable_parent(path).map(|_| ())
}

fn writable_parent(path: &Path) -> Result<&Path> {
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
        access(parent, AccessFlags::W_OK | AccessFlags::X_OK)
            .with_context(|| format!("cannot install managed file {}", path.display()))?;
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
