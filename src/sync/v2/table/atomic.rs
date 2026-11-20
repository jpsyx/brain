//! Atomic replacement of a workspace file.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

/// Replaces `path` with `bytes` through a sibling `.brain-sync-<uuid>.tmp`
/// file and a rename, so a reader sees the old file or the new one, never
/// part of either. Creates missing parent directories.
pub(super) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other(format!("{} has no parent", path.display())))?;
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".brain-sync-{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = File::create(&temp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
