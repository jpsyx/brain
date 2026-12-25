//! Descriptor-confined directory identity pinning, kernel `flock` ownership,
//! and safe private file writes (zero `unsafe`).

use std::{
    ffi::{OsStr, OsString},
    fs::OpenOptions,
    io::Write as _,
    os::{
        fd::RawFd,
        unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    },
    path::Path,
};

use brain_sync::durable::SyncDurably as _;
use nix::{
    errno::Errno,
    fcntl::{FlockArg, OFlag, open, openat},
    sys::stat::{Mode, SFlag, fchmod, fstat},
    unistd::{UnlinkatFlags, close, fsync, geteuid, unlinkat},
};

use crate::agent::AgentError;

/// Pinned kernel identity of a private launch bundle directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DirIdentity {
    pub(super) dev: u64,
    pub(super) ino: u64,
    pub(super) uid: u32,
}

/// Safe RAII wrapper around an open Unix file descriptor (zero `unsafe`).
pub(super) struct OwnedFd(RawFd);

impl OwnedFd {
    pub(super) const fn from_raw(fd: RawFd) -> Self {
        Self(fd)
    }

    pub(super) const fn raw(&self) -> RawFd {
        self.0
    }
}

impl Drop for OwnedFd {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

/// RAII kernel `flock(2)` guard over an owned descriptor.
///
/// `nix 0.28`'s `openat` returns `RawFd`, and `[lints.rust] unsafe_code = "forbid"`
/// prohibits `OwnedFd::from_raw_fd`; `nix::fcntl::flock` is the safe wrapper for
/// locking a descriptor opened via `openat`.
pub(super) struct OwnedLockedFd(OwnedFd);

impl OwnedLockedFd {
    #[allow(deprecated)]
    pub(super) fn try_lock_exclusive(fd: OwnedFd) -> Result<Self, (OwnedFd, Errno)> {
        match nix::fcntl::flock(fd.raw(), FlockArg::LockExclusiveNonblock) {
            Ok(()) => Ok(Self(fd)),
            Err(err) => Err((fd, err)),
        }
    }

    #[allow(deprecated)]
    pub(super) fn lock_exclusive(fd: OwnedFd) -> Result<Self, (OwnedFd, Errno)> {
        loop {
            match nix::fcntl::flock(fd.raw(), FlockArg::LockExclusive) {
                Ok(()) => return Ok(Self(fd)),
                Err(Errno::EINTR) => {}
                Err(err) => return Err((fd, err)),
            }
        }
    }

    pub(super) const fn raw(&self) -> RawFd {
        self.0.raw()
    }
}

impl Drop for OwnedLockedFd {
    #[allow(deprecated)]
    fn drop(&mut self) {
        let _ = nix::fcntl::flock(self.0.raw(), FlockArg::Unlock);
    }
}

pub(super) fn current_euid() -> u32 {
    geteuid().as_raw()
}

pub(super) const fn dir_flags() -> OFlag {
    OFlag::O_RDONLY
        .union(OFlag::O_DIRECTORY)
        .union(OFlag::O_NOFOLLOW)
        .union(OFlag::O_CLOEXEC)
}

pub(super) fn is_dir_mode(mode: nix::libc::mode_t) -> bool {
    SFlag::from_bits_truncate(mode & SFlag::S_IFMT.bits()) == SFlag::S_IFDIR
}

pub(super) fn is_regular_mode(mode: nix::libc::mode_t) -> bool {
    SFlag::from_bits_truncate(mode & SFlag::S_IFMT.bits()) == SFlag::S_IFREG
}

pub(super) fn has_group_or_other_perms(mode: nix::libc::mode_t) -> bool {
    Mode::from_bits_truncate(mode).intersects(Mode::S_IRWXG | Mode::S_IRWXO)
}

pub(super) fn stat_dir_identity(
    stat: &nix::sys::stat::FileStat,
    label: &str,
) -> Result<DirIdentity, AgentError> {
    if !is_dir_mode(stat.st_mode) {
        return Err(AgentError::Frontend(format!(
            "refusing non-directory {label}"
        )));
    }
    let dev = u64::try_from(stat.st_dev)
        .map_err(|_| AgentError::Frontend(format!("invalid device id inspecting {label}")))?;
    Ok(DirIdentity {
        dev,
        ino: stat.st_ino,
        uid: stat.st_uid,
    })
}

pub(super) fn fstat_owned_dir(fd: RawFd, label: &str) -> Result<DirIdentity, AgentError> {
    let st = fstat(fd).map_err(|error| AgentError::Frontend(format!("stat {label}: {error}")))?;
    let id = stat_dir_identity(&st, label)?;
    if id.uid != current_euid() {
        return Err(AgentError::Frontend(format!(
            "refusing {label} owned by unexpected uid"
        )));
    }
    Ok(id)
}

pub(super) fn verify_dir_identity(
    actual: DirIdentity,
    expected: DirIdentity,
    label: &str,
) -> Result<(), AgentError> {
    if actual.dev != expected.dev || actual.ino != expected.ino || actual.uid != expected.uid {
        return Err(AgentError::Frontend(format!(
            "refusing operation on {label}: directory identity changed"
        )));
    }
    if actual.uid != current_euid() {
        return Err(AgentError::Frontend(format!(
            "refusing operation on {label}: directory owner changed"
        )));
    }
    Ok(())
}

/// Open a directory relative to `parent_fd` with `O_NOFOLLOW | O_DIRECTORY | O_CLOEXEC`
/// and verify its pinned `(dev, ino, uid == geteuid())`.
///
/// Returns `Ok(None)` ONLY when the entry is genuinely absent (`ENOENT`).
pub(super) fn open_verified_dir_at(
    parent_fd: RawFd,
    name: &OsStr,
    expected: DirIdentity,
    label: &str,
) -> Result<Option<OwnedFd>, AgentError> {
    let fd = match openat(Some(parent_fd), Path::new(name), dir_flags(), Mode::empty()) {
        Ok(raw) => OwnedFd::from_raw(raw),
        Err(Errno::ENOENT) => return Ok(None),
        Err(Errno::ELOOP | Errno::ENOTDIR) => {
            return Err(AgentError::Frontend(format!(
                "refusing symlinked or non-directory {label}"
            )));
        }
        Err(error) => {
            return Err(AgentError::Frontend(format!("open {label}: {error}")));
        }
    };
    let actual = fstat_owned_dir(fd.raw(), label)?;
    verify_dir_identity(actual, expected, label)?;
    Ok(Some(fd))
}

/// Open `bundle_root`'s parent (`launches_dir`) and `bundle_root` itself via
/// `openat(O_NOFOLLOW | O_DIRECTORY | O_CLOEXEC)`, verifying `expected_id`.
///
/// Returns `Ok(None)` ONLY when `launches_dir` or `bundle_root` is genuinely
/// absent (`ENOENT`). Symlinks or `(dev, ino, uid)` mismatches fail closed.
pub(super) fn open_verified_bundle_path(
    bundle_root: &Path,
    expected_id: DirIdentity,
) -> Result<Option<(OwnedFd, OwnedFd, OsString)>, AgentError> {
    let Some(launches_dir) = bundle_root.parent() else {
        return Err(AgentError::Frontend(
            "invalid launch bundle path: missing parent".to_owned(),
        ));
    };
    let Some(bundle_name) = bundle_root.file_name() else {
        return Err(AgentError::Frontend(
            "invalid launch bundle path: missing name".to_owned(),
        ));
    };
    let launches_fd = match open(launches_dir, dir_flags(), Mode::empty()) {
        Ok(raw) => OwnedFd::from_raw(raw),
        Err(Errno::ENOENT) => return Ok(None),
        Err(Errno::ELOOP | Errno::ENOTDIR) => {
            return Err(AgentError::Frontend(
                "refusing symlinked or non-directory launches path".to_owned(),
            ));
        }
        Err(error) => {
            return Err(AgentError::Frontend(format!(
                "open launches directory: {error}"
            )));
        }
    };
    let _ = fstat_owned_dir(launches_fd.raw(), "launches directory")?;
    let Some(bundle_fd) =
        open_verified_dir_at(launches_fd.raw(), bundle_name, expected_id, "launch bundle root")?
    else {
        return Ok(None);
    };
    Ok(Some((launches_fd, bundle_fd, bundle_name.to_os_string())))
}

/// Create and write a private `0600` regular file inside a verified directory
/// descriptor without following symlinks and without `unsafe`:
///
/// 1. Exclusively create the file via `openat(dir_fd, name, O_CREAT | O_EXCL | O_NOFOLLOW)`,
///    enforce `fchmod(0o600)`, and capture its exact `(dev, ino)`.
/// 2. Reopen the existing file with `create(false) + O_NOFOLLOW + O_NONBLOCK`,
///    verify `(dev, ino, uid, nlink == 1, regular)` matches step 1 BEFORE
///    writing a single byte, then write and `sync_durably`.
pub(super) fn write_private_file_in_dir(
    dir_path: &Path,
    dir_fd: &OwnedFd,
    filename: &str,
    bytes: &[u8],
    sync_dir: bool,
    context_label: &str,
) -> Result<(), AgentError> {
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename == "."
        || filename == ".."
    {
        return Err(AgentError::Frontend(format!(
            "invalid filename for {context_label}"
        )));
    }
    let flags = OFlag::O_WRONLY
        | OFlag::O_CREAT
        | OFlag::O_EXCL
        | OFlag::O_NOFOLLOW
        | OFlag::O_CLOEXEC;
    let created_fd = openat(
        Some(dir_fd.raw()),
        Path::new(filename),
        flags,
        Mode::from_bits_truncate(0o600),
    )
    .map(OwnedFd::from_raw)
    .map_err(|error| AgentError::Frontend(format!("create {context_label}: {error}")))?;

    let write_result = (|| -> Result<(), AgentError> {
        fchmod(created_fd.raw(), Mode::from_bits_truncate(0o600))
            .map_err(|error| AgentError::Frontend(format!("chmod {context_label}: {error}")))?;
        let created_stat = fstat(created_fd.raw())
            .map_err(|error| AgentError::Frontend(format!("stat {context_label}: {error}")))?;
        let expected_euid = current_euid();
        let created_dev = u64::try_from(created_stat.st_dev)
            .map_err(|_| AgentError::Frontend(format!("invalid device id for {context_label}")))?;
        if !is_regular_mode(created_stat.st_mode)
            || created_stat.st_uid != expected_euid
            || u64::from(created_stat.st_nlink) != 1
        {
            return Err(AgentError::Frontend(format!(
                "refusing untrusted {context_label}"
            )));
        }

        // Open WITHOUT O_CREAT or O_TRUNC; if any parent component was swapped
        // concurrently, `(dev, ino)` will not match and zero bytes are written.
        let mut file = OpenOptions::new()
            .write(true)
            .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK).bits())
            .open(dir_path.join(filename))
            .map_err(|error| AgentError::Frontend(format!("open {context_label}: {error}")))?;
        let opened_meta = file
            .metadata()
            .map_err(|error| AgentError::Frontend(format!("inspect {context_label}: {error}")))?;
        if !opened_meta.file_type().is_file()
            || opened_meta.dev() != created_dev
            || opened_meta.ino() != created_stat.st_ino
            || opened_meta.uid() != expected_euid
            || opened_meta.nlink() != 1
        {
            return Err(AgentError::Frontend(format!(
                "refusing write to {context_label}: target identity changed"
            )));
        }
        file.write_all(bytes)
            .and_then(|()| file.sync_durably())
            .map_err(|error| AgentError::Frontend(format!("write {context_label}: {error}")))?;
        drop(file);
        if sync_dir {
            fsync(dir_fd.raw()).map_err(|error| {
                AgentError::Frontend(format!("sync directory for {context_label}: {error}"))
            })?;
        }
        Ok(())
    })();

    drop(created_fd);
    if write_result.is_err() {
        let _ = unlinkat(
            Some(dir_fd.raw()),
            Path::new(filename),
            UnlinkatFlags::NoRemoveDir,
        );
    }
    write_result
}
