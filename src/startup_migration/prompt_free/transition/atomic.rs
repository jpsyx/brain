//! Preflight and atomic replacement of managed lifecycle files.

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use anyhow::{Context as _, Result, ensure};
use brain_sync::durable::SyncDurably as _;
use nix::unistd::{AccessFlags, access};

const fn target_mode(executable: bool) -> u32 {
    if executable { 0o755 } else { 0o644 }
}

fn already_installed(path: &Path, bytes: &[u8], executable: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_file()
            && meta.mode() & 0o777 == target_mode(executable)
            && fs::read(path).is_ok_and(|current| current == bytes)
    })
}

pub(in crate::startup_migration) fn verify_write(
    path: &Path,
    bytes: &[u8],
    executable: bool,
) -> Result<()> {
    if already_installed(path, bytes, executable) {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    verify_rename(path)
        .with_context(|| format!("cannot install managed file {}", path.display()))?;
    verify_parent_for_write(path)
}

#[cfg(target_os = "macos")]
fn verify_rename(path: &Path) -> Result<()> {
    // Darwin's extended access checks (sys/unistd.h) include flags and ACLs.
    // Rename removes the old target and the temporary sibling's directory entry.
    const DELETE_OK: AccessFlags = AccessFlags::from_bits_retain(1 << 12);
    const RMFILE_OK: AccessFlags = AccessFlags::from_bits_retain(1 << 14);

    if path.try_exists()? {
        access(path, DELETE_OK)?;
    }
    if let Some(parent) = path.parent()
        && parent.try_exists()?
    {
        access(parent, RMFILE_OK)?;
    }
    Ok(())
}

/// Replacement creates a sibling and renames it. Check the nearest existing
/// directory without creating anything, including when the parent is missing.
pub(in crate::startup_migration) fn verify_parent_for_write(path: &Path) -> Result<()> {
    for parent in path.ancestors().skip(1) {
        match fs::symlink_metadata(parent) {
            Ok(meta) => ensure!(meta.is_dir(), "invalid hook directory {}", parent.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        }
        return access(parent, AccessFlags::W_OK | AccessFlags::X_OK)
            .with_context(|| format!("cannot install managed file {}", path.display()));
    }
    anyhow::bail!("missing parent directory for {}", path.display())
}

pub(in crate::startup_migration) fn atomic_write(
    path: &Path,
    bytes: &[u8],
    executable: bool,
) -> Result<()> {
    let mode = target_mode(executable);
    if already_installed(path, bytes, executable) {
        return Ok(());
    }
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("missing parent directory for {}", path.display()))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow::anyhow!("invalid file name for {}", path.display()))?;
    let tmp_name = format!(".{file_name}.brain-tmp-{}", uuid::Uuid::new_v4());
    let tmp_path = parent.join(tmp_name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp_path)?;
    file.write_all(bytes)?;
    file.sync_durably()?;
    drop(file);
    fs::set_permissions(&tmp_path, fs::Permissions::from_mode(mode))?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_durably();
    }
    Ok(())
}
