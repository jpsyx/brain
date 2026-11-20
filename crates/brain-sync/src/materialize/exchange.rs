//! The atomic file moves an install is built from (plan unit M2.4):
//! `renameat_with` with `EXCHANGE` or `NOREPLACE`, between directories opened
//! without following a link below the workspace root. There is no fallback
//! to a plain rename over a target.

use std::fs::File;
use std::os::fd::OwnedFd;
use std::path::Path;

use anyhow::{Context, bail};
use rustix::fs::{Mode, OFlags, RenameFlags};
use rustix::io::Errno;

use crate::model::RelPath;

/// How a move went, when it did not fail outright.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Moved {
    Done,
    /// `NOREPLACE` found something at the destination.
    Exists,
    /// The source or the target is gone.
    Missing,
    /// The filesystem cannot do this move atomically.
    Unsupported,
}

/// What an error from `renameat_with` means. `None`: a plain failure.
pub(super) fn classify(errno: Errno) -> Option<Moved> {
    match errno {
        Errno::EXIST => Some(Moved::Exists),
        Errno::NOENT => Some(Moved::Missing),
        Errno::NOTSUP | Errno::OPNOTSUPP | Errno::NOSYS | Errno::INVAL | Errno::XDEV => {
            Some(Moved::Unsupported)
        }
        _ => None,
    }
}

/// Moves `from_name` in `from` to `to_name` in `to`: swaps the two when
/// `exchange`, otherwise refuses to replace anything.
pub(super) fn swap(
    from: &OwnedFd,
    from_name: &str,
    to: &OwnedFd,
    to_name: &str,
    exchange: bool,
) -> anyhow::Result<Moved> {
    let flags = if exchange {
        RenameFlags::EXCHANGE
    } else {
        RenameFlags::NOREPLACE
    };
    match rustix::fs::renameat_with(from, from_name, to, to_name, flags) {
        Ok(()) => Ok(Moved::Done),
        Err(errno) => classify(errno).map_or_else(
            || Err(anyhow::Error::from(errno).context(format!("moving {from_name} to {to_name}"))),
            Ok,
        ),
    }
}

/// Opens a directory by its full path.
pub(super) fn open_dir(path: &Path) -> anyhow::Result<OwnedFd> {
    rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .with_context(|| format!("opening {}", path.display()))
}

/// The directory that holds `path` under `root`, and the path's last name.
/// No component below the root is followed when it is a link. With
/// `create`, missing directories are made. `None` when a directory is
/// missing and `create` is not set.
pub(super) fn open_parent(
    root: &Path,
    path: &RelPath,
    create: bool,
) -> anyhow::Result<Option<(OwnedFd, String)>> {
    let mut dir = open_dir(root)?;
    let mut parts = path.as_str().split('/').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return Ok(Some((dir, part.to_owned())));
        }
        if create {
            match rustix::fs::mkdirat(&dir, part, Mode::from_raw_mode(0o755)) {
                Ok(()) => fsync_dir(&dir)?,
                Err(Errno::EXIST) => {}
                Err(errno) => {
                    return Err(anyhow::Error::from(errno).context(format!("creating {part}")));
                }
            }
        }
        dir = match rustix::fs::openat(
            &dir,
            part,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(next) => next,
            Err(Errno::NOENT) if !create => return Ok(None),
            Err(errno) => {
                return Err(anyhow::Error::from(errno).context(format!("opening {part}")));
            }
        };
    }
    bail!("the path {path} has no name")
}

/// Sends a directory's entries to the drive (`fsync`). Durable once the
/// drive is flushed too (see [`flush_drive`]).
pub(super) fn fsync_dir(dir: &OwnedFd) -> anyhow::Result<()> {
    rustix::fs::fsync(dir).context("flushing a directory")
}

/// Sends a file's data and attributes to the drive (`fsync`). Durable once
/// the drive is flushed too (see [`flush_drive`]).
pub(super) fn fsync_file(file: &File) -> anyhow::Result<()> {
    rustix::fs::fsync(file).context("flushing a file")
}

/// Makes everything sent to the drive so far durable: on macOS
/// `F_FULLFSYNC`, which is `fsync` of `fd` and then a flush of the drive's
/// whole write cache, so one call after many `fsync`s does what one
/// `F_FULLFSYNC` each would (M2 review). Elsewhere `fsync` is already
/// durable and this is one more.
pub(super) fn flush_drive(fd: &impl std::os::fd::AsFd) -> anyhow::Result<()> {
    #[cfg(target_vendor = "apple")]
    let flushed = rustix::fs::fcntl_fullfsync(fd);
    #[cfg(not(target_vendor = "apple"))]
    let flushed = rustix::fs::fsync(fd);
    flushed.context("flushing the drive")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn exchange_swaps_two_files_on_this_filesystem() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a"), "a").unwrap();
        fs::write(dir.path().join("b"), "b").unwrap();
        let fd = open_dir(dir.path()).unwrap();
        assert_eq!(swap(&fd, "a", &fd, "b", true).unwrap(), Moved::Done);
        assert_eq!(fs::read_to_string(dir.path().join("a")).unwrap(), "b");
        assert_eq!(fs::read_to_string(dir.path().join("b")).unwrap(), "a");
        assert_eq!(swap(&fd, "a", &fd, "b", false).unwrap(), Moved::Exists);
        assert_eq!(swap(&fd, "a", &fd, "c", false).unwrap(), Moved::Done);
        assert_eq!(swap(&fd, "a", &fd, "b", true).unwrap(), Moved::Missing);
        assert_eq!(fs::read_to_string(dir.path().join("c")).unwrap(), "b");
    }

    #[test]
    fn not_supported_errors_defer_and_others_fail() {
        for errno in [
            Errno::NOTSUP,
            Errno::OPNOTSUPP,
            Errno::NOSYS,
            Errno::INVAL,
            Errno::XDEV,
        ] {
            assert_eq!(classify(errno), Some(Moved::Unsupported), "{errno:?}");
        }
        assert_eq!(classify(Errno::ACCESS), None);
        assert_eq!(classify(Errno::PERM), None);
    }

    #[test]
    fn a_link_below_the_root_is_never_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let outside = dir.path().join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        let path = RelPath::new("link/x.md").unwrap();
        assert!(open_parent(&root, &path, false).is_err());
        assert!(open_parent(&root, &path, true).is_err());
        let deep = RelPath::new("a/b/x.md").unwrap();
        assert!(open_parent(&root, &deep, false).unwrap().is_none());
        let (_, name) = open_parent(&root, &deep, true).unwrap().unwrap();
        assert_eq!(name, "x.md");
        assert!(root.join("a/b").is_dir());
    }
}
