//! Descriptor-confined cleanup for process-owned launch bundles.
//!
//! Every iteration re-opens `bundle_root` relative to `launches_fd` with
//! `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`, re-verifies its pinned
//! `(dev, ino, uid == geteuid())` via `fstat`, enumerates via `nix::dir::Dir`,
//! and unlinks via `nix::unistd::unlinkat` (zero `unsafe`). Owner lock/record
//! files are unlinked only after all recognized subdirectories are empty and no
//! unrecognized entries remain.

use std::{
    ffi::{OsStr, OsString},
    os::{
        fd::{AsRawFd as _, RawFd},
        unix::ffi::OsStrExt as _,
    },
    path::Path,
    thread,
    time::Duration,
};

use nix::{
    dir::Dir,
    errno::Errno,
    fcntl::AtFlags,
    sys::stat::{Mode, fstatat},
    unistd::{UnlinkatFlags, unlinkat},
};

use crate::agent::AgentError;

use super::{
    LIFECYCLE_SUBDIR,
    fd::{
        DirIdentity, dir_flags, fstat_owned_dir, is_dir_mode, open_verified_bundle_path,
        stat_dir_identity, verify_dir_identity,
    },
    owner::{OWNER_LEASE_NAME, OWNER_RECORD_FILE, OWNER_RECORD_TMP},
};

// "opencode" stays recognized so a bundle an older Brain left behind is still cleaned.
const RECOGNIZED_SUBDIRS: [&str; 5] = [LIFECYCLE_SUBDIR, "claude", "codex", "opencode", "pi"];
const RECOGNIZED_FILES: [&str; 3] = [OWNER_RECORD_TMP, OWNER_RECORD_FILE, OWNER_LEASE_NAME];
const CLEANUP_RETRY_ATTEMPTS: usize = 12;
const CLEANUP_RETRY_DELAY: Duration = Duration::from_millis(25);
const MAX_SUBTREE_DEPTH: usize = 64;

/// Remove ONLY recognized bundle entries under the exact `(dev, ino, uid)`
/// pinned `bundle_root` without ever traversing symlinks or touching a
/// replacement directory.
pub(super) fn remove_bundle_safely(
    bundle_root: &Path,
    expected_id: DirIdentity,
) -> Result<(), AgentError> {
    let Some((launches_fd, verified_bundle_fd, bundle_name)) =
        open_verified_bundle_path(bundle_root, expected_id)?
    else {
        return Ok(());
    };
    drop(verified_bundle_fd);
    remove_bundle_safely_at(launches_fd.raw(), &bundle_name, expected_id)
}

/// Descriptor-confined removal relative to an open `launches_fd` parent.
pub(super) fn remove_bundle_safely_at(
    launches_fd: RawFd,
    bundle_name: &OsStr,
    expected_id: DirIdentity,
) -> Result<(), AgentError> {
    let mut noop_hooks = CleanupHooks::default();
    remove_bundle_safely_at_with_hooks(launches_fd, bundle_name, expected_id, &mut noop_hooks)
}

#[derive(Default)]
pub(super) struct CleanupHooks<'a> {
    pub(super) on_retry_sleep: Option<&'a mut dyn FnMut(usize)>,
    pub(super) before_subdir_open: Option<&'a mut dyn FnMut(&OsStr)>,
}

pub(super) fn remove_bundle_safely_at_with_hooks(
    launches_fd: RawFd,
    bundle_name: &OsStr,
    expected_id: DirIdentity,
    hooks: &mut CleanupHooks<'_>,
) -> Result<(), AgentError> {
    for attempt in 0..CLEANUP_RETRY_ATTEMPTS {
        let Some(mut bundle_dir) = open_verified_dir_handle_at(
            launches_fd,
            bundle_name,
            expected_id,
            "launch bundle root",
        )?
        else {
            return Ok(());
        };

        sweep_recognized_subdirs_at(bundle_dir.as_raw_fd(), hooks);

        match classify_remaining_entries(&mut bundle_dir) {
            RemainingEntries::UnrecognizedEntryPresent => {
                return Err(AgentError::Frontend(
                    "remove launch bundle dir: unrecognized entry present".to_owned(),
                ));
            }
            RemainingEntries::RecognizedSubdirsRemain => {
                drop(bundle_dir);
                if attempt + 1 < CLEANUP_RETRY_ATTEMPTS {
                    if let Some(cb) = hooks.on_retry_sleep.as_deref_mut() {
                        cb(attempt);
                    }
                    thread::sleep(CLEANUP_RETRY_DELAY);
                    continue;
                }
                return Err(AgentError::Frontend(
                    "remove launch bundle dir: retries exhausted".to_owned(),
                ));
            }
            RemainingEntries::ReadyToUnlinkOwnerFiles => {}
        }

        // Only unlink owner files once all recognized subdirs are empty/gone
        // and no unrecognized entries remain (PROD-N1).
        for file_name in RECOGNIZED_FILES {
            let _ = unlinkat(
                Some(bundle_dir.as_raw_fd()),
                Path::new(file_name),
                UnlinkatFlags::NoRemoveDir,
            );
        }

        // Re-verify `(dev, ino, uid)` immediately before removing `bundle_root`.
        match fstatat(
            Some(launches_fd),
            Path::new(bundle_name),
            AtFlags::AT_SYMLINK_NOFOLLOW,
        ) {
            Err(Errno::ENOENT) => return Ok(()),
            Ok(st) => {
                let actual = stat_dir_identity(&st, "launch bundle root")?;
                verify_dir_identity(actual, expected_id, "launch bundle root")?;
            }
            Err(error) => {
                return Err(AgentError::Frontend(format!(
                    "re-verify launch bundle root before removal: {error}"
                )));
            }
        }

        drop(bundle_dir);
        match unlinkat(
            Some(launches_fd),
            Path::new(bundle_name),
            UnlinkatFlags::RemoveDir,
        ) {
            Ok(()) | Err(Errno::ENOENT) => return Ok(()),
            Err(Errno::ENOTEMPTY | Errno::EEXIST) if attempt + 1 < CLEANUP_RETRY_ATTEMPTS => {
                if let Some(cb) = hooks.on_retry_sleep.as_deref_mut() {
                    cb(attempt);
                }
                thread::sleep(CLEANUP_RETRY_DELAY);
            }
            Err(error) => {
                return Err(AgentError::Frontend(format!(
                    "remove launch bundle dir: {error}"
                )));
            }
        }
    }

    Err(AgentError::Frontend(
        "remove launch bundle dir: retries exhausted".to_owned(),
    ))
}

fn open_verified_dir_handle_at(
    parent_fd: RawFd,
    name: &OsStr,
    expected: DirIdentity,
    label: &str,
) -> Result<Option<Dir>, AgentError> {
    let dir = match Dir::openat(Some(parent_fd), Path::new(name), dir_flags(), Mode::empty()) {
        Ok(dir) => dir,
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
    let actual = fstat_owned_dir(dir.as_raw_fd(), label)?;
    verify_dir_identity(actual, expected, label)?;
    Ok(Some(dir))
}

enum RemainingEntries {
    ReadyToUnlinkOwnerFiles,
    RecognizedSubdirsRemain,
    UnrecognizedEntryPresent,
}

fn classify_remaining_entries(bundle_dir: &mut Dir) -> RemainingEntries {
    let mut subdirs_remain = false;
    for entry in bundle_dir.iter() {
        let Ok(entry) = entry else {
            return RemainingEntries::UnrecognizedEntryPresent;
        };
        let bytes = entry.file_name().to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        let Ok(name) = std::str::from_utf8(bytes) else {
            return RemainingEntries::UnrecognizedEntryPresent;
        };
        if RECOGNIZED_SUBDIRS.contains(&name) {
            subdirs_remain = true;
        } else if !RECOGNIZED_FILES.contains(&name) {
            return RemainingEntries::UnrecognizedEntryPresent;
        }
    }
    if subdirs_remain {
        RemainingEntries::RecognizedSubdirsRemain
    } else {
        RemainingEntries::ReadyToUnlinkOwnerFiles
    }
}

fn sweep_recognized_subdirs_at(bundle_fd: RawFd, hooks: &mut CleanupHooks<'_>) {
    for subdir_name in RECOGNIZED_SUBDIRS {
        let name = OsStr::new(subdir_name);
        let Ok(st) = fstatat(Some(bundle_fd), Path::new(name), AtFlags::AT_SYMLINK_NOFOLLOW) else {
            continue;
        };
        if is_dir_mode(st.st_mode) {
            if let Some(cb) = hooks.before_subdir_open.as_deref_mut() {
                cb(name);
            }
            remove_recognized_subtree_at(bundle_fd, name, 0);
        } else {
            // Unlink symlinks, regular files, FIFOs, sockets, etc. without
            // ever traversing a symlink target (PROD-N2).
            let _ = unlinkat(Some(bundle_fd), Path::new(name), UnlinkatFlags::NoRemoveDir);
        }
    }
}

/// Recursively remove a recognized bundle subdirectory relative to `parent_fd`
/// using descriptor-confined `Dir::openat(O_NOFOLLOW)` + `unlinkat`.
fn remove_recognized_subtree_at(parent_fd: RawFd, name: &OsStr, depth: usize) {
    if depth >= MAX_SUBTREE_DEPTH {
        return;
    }
    let mut dir = match Dir::openat(Some(parent_fd), Path::new(name), dir_flags(), Mode::empty()) {
        Ok(dir) => dir,
        Err(Errno::ELOOP | Errno::ENOTDIR) => {
            // Swapped to a symlink or non-directory between fstatat and openat:
            // never descend; safely unlink only the non-directory link itself.
            let _ = unlinkat(Some(parent_fd), Path::new(name), UnlinkatFlags::NoRemoveDir);
            return;
        }
        Err(_) => return,
    };

    let mut child_names: Vec<OsString> = Vec::new();
    for entry in dir.iter().flatten() {
        let bytes = entry.file_name().to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        child_names.push(OsStr::from_bytes(bytes).to_os_string());
    }

    let dir_fd = dir.as_raw_fd();
    for child_name in &child_names {
        let Ok(st) = fstatat(
            Some(dir_fd),
            Path::new(child_name),
            AtFlags::AT_SYMLINK_NOFOLLOW,
        ) else {
            continue;
        };
        if is_dir_mode(st.st_mode) {
            remove_recognized_subtree_at(dir_fd, child_name, depth + 1);
        } else {
            // Removes regular files, symlinks, FIFOs, Unix sockets, etc. (PROD-N2).
            let _ = unlinkat(
                Some(dir_fd),
                Path::new(child_name),
                UnlinkatFlags::NoRemoveDir,
            );
        }
    }

    drop(dir);
    let _ = unlinkat(Some(parent_fd), Path::new(name), UnlinkatFlags::RemoveDir);
}
