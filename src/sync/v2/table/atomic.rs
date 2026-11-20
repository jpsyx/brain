//! Atomic replacement of a workspace file.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

const PREFIX: &str = ".brain-sync-";
const SUFFIX: &str = ".tmp";

/// Replaces `path` with `bytes` through a sibling `.brain-sync-<uuid>.tmp`
/// file and a rename, so a reader sees the old file or the new one, never
/// part of either. Creates missing parent directories.
///
/// First removes every `.brain-sync-*.tmp` file in the directory: one is
/// left only by a write that died before its rename. Every caller holds the
/// task-store lock, so no other write of ours is in flight there.
pub(super) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other(format!("{} has no parent", path.display())))?;
    fs::create_dir_all(parent)?;
    sweep(parent);
    let temp = parent.join(format!("{PREFIX}{}{SUFFIX}", uuid::Uuid::new_v4().simple()));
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

/// Removes `path`, after sweeping its directory as [`replace`] does. An
/// absent file is already removed.
pub(super) fn remove(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        sweep(parent);
    }
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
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
        replace(&target, b"task_uuid\n").expect("the replace succeeds");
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
