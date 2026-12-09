//! Replacing a document only while it holds what the adapter read
//! (milestone review of M3, design R4).
//!
//! An adapter reads a file, `decide` runs, then the adapter replaces the
//! file. A save between the read and the rename would be replaced unseen.
//! These helpers swap the new file in atomically and check what they
//! displaced: when it is not what was read, the displaced file is put back
//! and the write answers `Busy`, so the engine's next write captures the
//! save first. Nothing is ever replaced by a plain rename over a file whose
//! content was not compared.

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;

use super::TableError;
use crate::durable::SyncDurably as _;

/// The temporary sibling's name: `.brain-sync-<uuid>.tmp`.
const PREFIX: &str = ".brain-sync-";
const SUFFIX: &str = ".tmp";

/// Writes `bytes` to `path` through a synced sibling temporary file, only
/// while `path` holds `read` (`None`: absent). Creates missing parents.
///
/// # Errors
///
/// `Busy` when `path` no longer holds `read`; the file is then as it was.
/// `Io` when a file operation fails.
pub fn replace_if_unchanged(
    path: &Path,
    read: Option<&[u8]>,
    bytes: &[u8],
) -> Result<(), TableError> {
    replace(path, read, bytes, None)
}

/// As [`replace_if_unchanged`], with the new file modified at `modified`.
///
/// For a write that is no edit of the document, such as a derived value
/// regenerated: the engine dates an edit it captures in a document by the
/// file's modification time, so the file keeps its own. The time is set
/// before the swap, so the path never shows another.
///
/// # Errors
///
/// As [`replace_if_unchanged`].
pub fn replace_if_unchanged_dated(
    path: &Path,
    read: Option<&[u8]>,
    bytes: &[u8],
    modified: SystemTime,
) -> Result<(), TableError> {
    replace(path, read, bytes, Some(modified))
}

fn replace(
    path: &Path,
    read: Option<&[u8]>,
    bytes: &[u8],
    modified: Option<SystemTime>,
) -> Result<(), TableError> {
    let parent = parent(path)?;
    fs::create_dir_all(parent)?;
    let temp = sibling(parent);
    let staged = File::create(&temp).and_then(|mut file| {
        file.write_all(bytes)?;
        if let Some(modified) = modified {
            file.set_modified(modified)?;
        }
        file.sync_durably()?;
        file.metadata()
    });
    let result = match staged {
        Ok(meta) => read.map_or_else(
            || put_new(&temp, path),
            |read| swap_in(&temp, path, read, meta.ino()),
        ),
        Err(error) => Err(TableError::Io(error)),
    };
    // After a swap the temporary name holds the file it displaced or ours;
    // after a move it is gone.
    let _ = fs::remove_file(&temp);
    result?;
    flush_folder(parent)
}

/// Removes `path` only while it holds `read`.
///
/// # Errors
///
/// `Busy` when `path` no longer holds `read` or is gone; the file is then
/// as it was. `Io` when a file operation fails.
pub fn remove_if_unchanged(path: &Path, read: &[u8]) -> Result<(), TableError> {
    let aside = sibling(parent(path)?);
    match renameat_with(CWD, path, CWD, &aside, RenameFlags::NOREPLACE) {
        Ok(()) => {}
        Err(Errno::NOENT) => return Err(TableError::Busy),
        Err(errno) if unsupported(errno) => {
            if fs::read(path)? != read {
                return Err(TableError::Busy);
            }
            fs::remove_file(path)?;
            return flush_folder(parent(path)?);
        }
        Err(errno) => return Err(TableError::Io(errno.into())),
    }
    let displaced = fs::read(&aside);
    if displaced
        .as_deref()
        .is_ok_and(|displaced| displaced == read)
    {
        fs::remove_file(&aside)?;
        return flush_folder(parent(path)?);
    }
    // A save landed after the read: put it back. Something saved at the path
    // since is newer still and stays.
    if renameat_with(CWD, &aside, CWD, path, RenameFlags::NOREPLACE).is_err() {
        let _ = fs::remove_file(&aside);
    }
    displaced?;
    Err(TableError::Busy)
}

/// Moves the temporary file to `path`, which was absent when read.
fn put_new(temp: &Path, path: &Path) -> Result<(), TableError> {
    match renameat_with(CWD, temp, CWD, path, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(Errno::EXIST) => Err(TableError::Busy),
        Err(errno) if unsupported(errno) => {
            if fs::symlink_metadata(path).is_ok() {
                return Err(TableError::Busy);
            }
            Ok(fs::rename(temp, path)?)
        }
        Err(errno) => Err(TableError::Io(errno.into())),
    }
}

/// Exchanges the temporary file (inode `ours`) with `path`, then checks
/// the displaced file is `read`. When it is not, swaps it back unless the
/// path was replaced again since, and answers `Busy`.
fn swap_in(temp: &Path, path: &Path, read: &[u8], ours: u64) -> Result<(), TableError> {
    match renameat_with(CWD, temp, CWD, path, RenameFlags::EXCHANGE) {
        Ok(()) => {}
        Err(Errno::NOENT) => return Err(TableError::Busy),
        Err(errno) if unsupported(errno) => {
            return match fs::read(path) {
                Ok(now) if now == read => Ok(fs::rename(temp, path)?),
                Ok(_) => Err(TableError::Busy),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Err(TableError::Busy),
                Err(error) => Err(TableError::Io(error)),
            };
        }
        Err(errno) => return Err(TableError::Io(errno.into())),
    }
    let displaced = fs::read(temp);
    if displaced
        .as_deref()
        .is_ok_and(|displaced| displaced == read)
    {
        return Ok(());
    }
    let still_ours = fs::symlink_metadata(path).is_ok_and(|meta| meta.ino() == ours);
    if still_ours {
        renameat_with(CWD, temp, CWD, path, RenameFlags::EXCHANGE)
            .map_err(|errno| TableError::Io(errno.into()))?;
    }
    displaced?;
    Err(TableError::Busy)
}

/// Sends `folder`'s entries to the drive, so the rename or removal just
/// made survives a power cut (final review I3). The file's own bytes were
/// synced before the rename.
fn flush_folder(folder: &Path) -> Result<(), TableError> {
    File::open(folder)?.sync_durably()?;
    #[cfg(test)]
    FLUSHED.with(|flushed| flushed.borrow_mut().push(folder.to_path_buf()));
    Ok(())
}

#[cfg(test)]
thread_local! {
    static FLUSHED: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The folders flushed on this thread since the last call.
#[cfg(test)]
fn take_flushed() -> Vec<PathBuf> {
    FLUSHED.with(|flushed| std::mem::take(&mut *flushed.borrow_mut()))
}

/// True when the filesystem cannot make this move atomically.
fn unsupported(errno: Errno) -> bool {
    matches!(
        errno,
        Errno::NOTSUP | Errno::OPNOTSUPP | Errno::NOSYS | Errno::INVAL | Errno::XDEV
    )
}

fn parent(path: &Path) -> Result<&Path, TableError> {
    path.parent().ok_or_else(|| {
        TableError::Io(io::Error::other(format!(
            "{} has no parent",
            path.display()
        )))
    })
}

fn sibling(parent: &Path) -> PathBuf {
    parent.join(format!("{PREFIX}{}{SUFFIX}", uuid::Uuid::new_v4().simple()))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;

    fn left(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn every_replacement_flushes_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("p");
        let path = folder.join("t.txt");
        take_flushed();

        replace_if_unchanged(&path, None, b"new").unwrap();
        assert_eq!(take_flushed(), vec![folder.clone()], "a new file");
        replace_if_unchanged(&path, Some(b"new"), b"newer").unwrap();
        assert_eq!(take_flushed(), vec![folder.clone()], "a swap");
        remove_if_unchanged(&path, b"newer").unwrap();
        assert_eq!(take_flushed(), vec![folder], "a removal");
        let busy = replace_if_unchanged(&path, Some(b"gone"), b"x");
        assert!(matches!(busy, Err(TableError::Busy)), "{busy:?}");
        assert!(take_flushed().is_empty(), "nothing changed");
    }

    #[test]
    fn a_file_that_still_holds_what_was_read_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.txt");
        fs::write(&path, "old").unwrap();
        replace_if_unchanged(&path, Some(b"old"), b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(left(dir.path()), ["t.txt"]);
    }

    #[test]
    fn a_dated_replace_gives_the_new_file_that_modification_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.txt");
        let edited = SystemTime::UNIX_EPOCH + Duration::from_nanos(1_600_000_000_123_456_789);
        fs::write(&path, "old").unwrap();
        replace_if_unchanged_dated(&path, Some(b"old"), b"new", edited).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), edited);
        let saved = replace_if_unchanged_dated(&path, Some(b"old"), b"newer", edited);
        assert!(matches!(saved, Err(TableError::Busy)), "{saved:?}");
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(left(dir.path()), ["t.txt"]);
    }

    #[test]
    fn a_save_since_the_read_is_kept_and_the_write_is_busy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.txt");
        fs::write(&path, "saved since").unwrap();
        let answer = replace_if_unchanged(&path, Some(b"old"), b"new");
        assert!(matches!(answer, Err(TableError::Busy)), "{answer:?}");
        assert_eq!(fs::read(&path).unwrap(), b"saved since");
        assert_eq!(left(dir.path()), ["t.txt"]);
    }

    #[test]
    fn a_file_created_or_removed_since_the_read_makes_the_write_busy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/t.txt");
        replace_if_unchanged(&path, None, b"first").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");
        let created = replace_if_unchanged(&path, None, b"second");
        assert!(matches!(created, Err(TableError::Busy)), "{created:?}");
        assert_eq!(fs::read(&path).unwrap(), b"first");
        fs::remove_file(&path).unwrap();
        let removed = replace_if_unchanged(&path, Some(b"first"), b"third");
        assert!(matches!(removed, Err(TableError::Busy)), "{removed:?}");
        assert!(!path.exists());
        assert_eq!(left(&dir.path().join("sub")).len(), 0);
    }

    #[test]
    fn a_removal_happens_only_while_the_file_holds_what_was_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.txt");
        fs::write(&path, "saved since").unwrap();
        let answer = remove_if_unchanged(&path, b"old");
        assert!(matches!(answer, Err(TableError::Busy)), "{answer:?}");
        assert_eq!(fs::read(&path).unwrap(), b"saved since");
        assert_eq!(left(dir.path()), ["t.txt"]);
        remove_if_unchanged(&path, b"saved since").unwrap();
        assert_eq!(left(dir.path()).len(), 0);
        let gone = remove_if_unchanged(&path, b"saved since");
        assert!(matches!(gone, Err(TableError::Busy)), "{gone:?}");
    }
}
