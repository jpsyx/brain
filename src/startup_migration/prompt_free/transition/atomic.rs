//! Preflight and atomic replacement of managed lifecycle files.

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use crate::startup_migration::destination;
use anyhow::Result;
use brain_sync::durable::SyncDurably as _;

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

/// Check that [`atomic_write`] can do its work. Returns whether it has any.
pub(in crate::startup_migration) fn verify_write(
    path: &Path,
    bytes: &[u8],
    executable: bool,
) -> Result<bool> {
    if already_installed(path, bytes, executable) {
        return Ok(false);
    }
    destination::verify_replacement(path)?;
    Ok(true)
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
