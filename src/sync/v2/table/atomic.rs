//! Atomic replacement of a workspace file.

use std::fs;
use std::io;
use std::path::Path;
use std::time::SystemTime;

use brain_sync::table::{
    TableError, remove_if_unchanged, replace_if_unchanged, replace_if_unchanged_dated,
};

const PREFIX: &str = ".brain-sync-";
const SUFFIX: &str = ".tmp";

/// Replaces `path` with `bytes` through a sibling `.brain-sync-<uuid>.tmp`
/// file swapped in, so a reader sees the old file or the new one, never
/// part of either, and only while `path` holds `read` (`None`: absent):
/// a save made since the read is kept and the write is `Busy` (design R4).
/// Creates missing parent directories.
///
/// First removes every `.brain-sync-*.tmp` file in the directory: one is
/// left only by a write that died before it finished. Every caller holds the
/// task-store lock, so no other write of ours is in flight there.
pub(super) fn replace(path: &Path, read: Option<&[u8]>, bytes: &[u8]) -> Result<(), TableError> {
    prepare(path)?;
    replace_if_unchanged(path, read, bytes)
}

/// As [`replace`], with the new file modified at `modified`: for a write
/// that is no edit of the document, which keeps the time of its last edit.
pub(super) fn replace_dated(
    path: &Path,
    read: Option<&[u8]>,
    bytes: &[u8],
    modified: SystemTime,
) -> Result<(), TableError> {
    prepare(path)?;
    replace_if_unchanged_dated(path, read, bytes, modified)
}

/// Creates `path`'s missing parents and sweeps its directory.
fn prepare(path: &Path) -> Result<(), TableError> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other(format!("{} has no parent", path.display())))?;
    fs::create_dir_all(parent)?;
    sweep(parent);
    Ok(())
}

/// Removes `path`, which held `read`, after sweeping its directory as
/// [`replace`] does. An absent file is already removed; a file that no
/// longer holds `read` is kept and the removal is `Busy`.
pub(super) fn remove(path: &Path, read: Option<&[u8]>) -> Result<(), TableError> {
    if let Some(parent) = path.parent() {
        sweep(parent);
    }
    read.map_or(Ok(()), |read| remove_if_unchanged(path, read))
}

/// Removes the temporary files dead writes left in `dir`. Best effort: one
/// that cannot be removed is tried again by the next write.
fn sweep(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let stale = name
            .to_str()
            .is_some_and(|name| name.starts_with(PREFIX) && name.ends_with(SUFFIX));
        if stale && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replace_sweeps_temporary_files_an_earlier_one_left() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let target = dir.path().join("tasks.csv");
        let stale = dir.path().join(".brain-sync-0123abcd.tmp");
        let unrelated = dir.path().join(".brain-sync-notes.md");
        fs::write(&stale, "half a table").expect("a stale temporary file");
        fs::write(&unrelated, "kept").expect("an unrelated file");
        replace(&target, None, b"task_uuid\n").expect("the replace succeeds");
        assert_eq!(fs::read(&target).expect("the target"), b"task_uuid\n");
        assert!(!stale.exists(), "the stale temporary file was kept");
        assert!(unrelated.exists());
        let left: Vec<_> = fs::read_dir(dir.path())
            .expect("list")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(left.len(), 2, "{left:?}");
    }
}
