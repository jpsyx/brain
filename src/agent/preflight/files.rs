//! Descriptor-confined verification of workspace-relative lifecycle files.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use crate::workspace::WorkspaceId;

/// Maximum bytes read from one confined lifecycle file (1 MiB).
pub(crate) const MAX_LIFECYCLE_FILE_BYTES: usize = 1_024 * 1_024;
const MAX_MANIFEST_BYTES: usize = 64 * 1_024;
const WORKSPACE_MANIFEST_REL: &str = ".config/workspace.json";

/// Failure while verifying a confined workspace file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileVerifyError {
    InvalidPath,
    NotFound,
    SymlinkOrEscape,
    NotRegularFile,
    HardLinked,
    UntrustedPermissions,
    UnexpectedOwner,
    TooLarge,
    ChangedDuringRead,
    ContentMismatch,
    WorkspaceMismatch,
    #[cfg(not(unix))]
    UnsupportedPlatform,
    Io,
}

/// Verified opened-file identity captured from `fstat` on a confined descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OpenedFileFacts {
    pub(crate) device: u64,
    pub(crate) inode: u64,
    pub(crate) length: u64,
    pub(crate) mtime_secs: i64,
    pub(crate) mtime_nanos: i64,
    pub(crate) mode: u32,
    pub(crate) nlink: u64,
    pub(crate) uid: u32,
}

/// Verified file bytes and descriptor identity for one workspace-relative artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VerifiedFile {
    pub(crate) relative_path: PathBuf,
    pub(crate) facts: OpenedFileFacts,
    pub(crate) bytes: Vec<u8>,
}

/// Collection of verified workspace inputs anchored to one canonical root identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VerifiedInputs {
    canonical_root: PathBuf,
    root_device: u64,
    root_inode: u64,
    expected_workspace_id: Option<WorkspaceId>,
    files: BTreeMap<PathBuf, VerifiedFile>,
}

impl VerifiedInputs {
    #[cfg(test)]
    #[must_use]
    pub(crate) fn canonical_root(&self) -> &Path {
        &self.canonical_root
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn file(&self, relative: &Path) -> Option<&VerifiedFile> {
        self.files.get(relative)
    }

    /// Re-verify workspace anchor identity, optional manifest UUID, and every
    /// recorded file descriptor identity without following symlinks.
    pub(crate) fn recheck(&self) -> Result<(), FileVerifyError> {
        recheck_unix(self)
    }
}

/// Verify one or more workspace-relative lifecycle files against expected bytes
/// through descriptor-confined `openat` traversal.
pub(crate) fn verify_workspace_files(
    workspace_root: &Path,
    expected_workspace_id: Option<WorkspaceId>,
    specs: &[(&Path, &[u8])],
) -> Result<VerifiedInputs, FileVerifyError> {
    verify_workspace_files_unix(workspace_root, expected_workspace_id, specs)
}

/// Verify a single workspace-relative static file matches `expected_contents`.
pub(crate) fn verify_static_file_contents(
    workspace_root: &Path,
    relative: &Path,
    expected_contents: &[u8],
) -> Result<(), FileVerifyError> {
    verify_workspace_files(workspace_root, None, &[(relative, expected_contents)]).map(|_| ())
}

#[cfg(not(unix))]
fn verify_workspace_files_unix(
    _workspace_root: &Path,
    _expected_workspace_id: Option<WorkspaceId>,
    _specs: &[(&Path, &[u8])],
) -> Result<VerifiedInputs, FileVerifyError> {
    Err(FileVerifyError::UnsupportedPlatform)
}

#[cfg(not(unix))]
fn recheck_unix(_inputs: &VerifiedInputs) -> Result<(), FileVerifyError> {
    Err(FileVerifyError::UnsupportedPlatform)
}

#[cfg(unix)]
mod unix_impl {
    use std::{
        collections::BTreeMap,
        ffi::OsStr,
        os::fd::RawFd,
        path::{Component, Path, PathBuf},
    };

    use nix::{
        errno::Errno,
        fcntl::{OFlag, open, openat},
        sys::stat::{Mode, SFlag, fstat},
        unistd::{close, read},
    };

    use super::{
        FileVerifyError, MAX_LIFECYCLE_FILE_BYTES, MAX_MANIFEST_BYTES, OpenedFileFacts,
        VerifiedFile, VerifiedInputs, WORKSPACE_MANIFEST_REL,
    };
    use crate::workspace::{WorkspaceId, WorkspaceManifest};

    struct OwnedFd(RawFd);

    impl OwnedFd {
        const fn raw(&self) -> RawFd {
            self.0
        }
    }

    impl Drop for OwnedFd {
        fn drop(&mut self) {
            let _ = close(self.0);
        }
    }

    const fn dir_flags() -> OFlag {
        OFlag::O_DIRECTORY
            .union(OFlag::O_RDONLY)
            .union(OFlag::O_CLOEXEC)
            .union(OFlag::O_NOFOLLOW)
    }

    const fn file_flags() -> OFlag {
        OFlag::O_RDONLY
            .union(OFlag::O_NOFOLLOW)
            .union(OFlag::O_CLOEXEC)
            .union(OFlag::O_NONBLOCK)
    }

    fn map_open_errno(errno: Errno) -> FileVerifyError {
        match errno {
            Errno::ENOENT => FileVerifyError::NotFound,
            Errno::ELOOP => FileVerifyError::SymlinkOrEscape,
            Errno::ENOTDIR | Errno::EISDIR => FileVerifyError::NotRegularFile,
            _ => FileVerifyError::Io,
        }
    }

    fn fd_facts(fd: RawFd) -> Result<(OpenedFileFacts, SFlag), FileVerifyError> {
        let stat = fstat(fd).map_err(|_| FileVerifyError::Io)?;
        let facts = OpenedFileFacts {
            device: u64::try_from(stat.st_dev).map_err(|_| FileVerifyError::Io)?,
            inode: stat.st_ino,
            length: u64::try_from(stat.st_size).map_err(|_| FileVerifyError::Io)?,
            mtime_secs: stat.st_mtime,
            mtime_nanos: stat.st_mtime_nsec,
            mode: u32::from(stat.st_mode),
            nlink: u64::from(stat.st_nlink),
            uid: stat.st_uid,
        };
        Ok((facts, SFlag::from_bits_truncate(stat.st_mode)))
    }

    fn open_canonical_anchor(
        workspace_root: &Path,
    ) -> Result<(PathBuf, OwnedFd, u64, u64, u32), FileVerifyError> {
        let canonical = std::fs::canonicalize(workspace_root).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                FileVerifyError::NotFound
            } else {
                FileVerifyError::Io
            }
        })?;
        let flags = OFlag::O_DIRECTORY
            .union(OFlag::O_RDONLY)
            .union(OFlag::O_CLOEXEC);
        let fd = open(&canonical, flags, Mode::empty())
            .map(OwnedFd)
            .map_err(map_open_errno)?;
        let (facts, file_type) = fd_facts(fd.raw())?;
        if !file_type.contains(SFlag::S_IFDIR) {
            return Err(FileVerifyError::NotRegularFile);
        }
        Ok((canonical, fd, facts.device, facts.inode, facts.uid))
    }

    fn parse_relative_components(relative: &Path) -> Result<Vec<&OsStr>, FileVerifyError> {
        if relative.is_absolute() {
            return Err(FileVerifyError::InvalidPath);
        }
        let mut parts = Vec::new();
        for component in relative.components() {
            match component {
                Component::Normal(part) => parts.push(part),
                _ => return Err(FileVerifyError::InvalidPath),
            }
        }
        if parts.is_empty() {
            return Err(FileVerifyError::InvalidPath);
        }
        Ok(parts)
    }

    fn walk_to_parent<'a>(
        anchor: &OwnedFd,
        expected_uid: u32,
        parts: &'a [&OsStr],
    ) -> Result<(Option<OwnedFd>, &'a OsStr), FileVerifyError> {
        let (leaf, parents) = parts.split_last().ok_or(FileVerifyError::InvalidPath)?;
        let mut current: Option<OwnedFd> = None;
        for segment in parents {
            let parent_fd = current.as_ref().map_or_else(|| anchor.raw(), OwnedFd::raw);
            let next_fd = openat(Some(parent_fd), *segment, dir_flags(), Mode::empty())
                .map(OwnedFd)
                .map_err(|errno| match errno {
                    Errno::ENOTDIR => FileVerifyError::SymlinkOrEscape,
                    other => map_open_errno(other),
                })?;
            let (facts, file_type) = fd_facts(next_fd.raw())?;
            if !file_type.contains(SFlag::S_IFDIR) {
                return Err(FileVerifyError::NotRegularFile);
            }
            if facts.uid != expected_uid {
                return Err(FileVerifyError::UnexpectedOwner);
            }
            if facts.mode & 0o002 != 0 {
                return Err(FileVerifyError::UntrustedPermissions);
            }
            current = Some(next_fd);
        }
        Ok((current, *leaf))
    }

    fn open_and_verify_leaf(
        anchor: &OwnedFd,
        expected_uid: u32,
        relative: &Path,
        max_bytes: usize,
    ) -> Result<(OpenedFileFacts, Vec<u8>), FileVerifyError> {
        let parts = parse_relative_components(relative)?;
        let (parent_owned, leaf) = walk_to_parent(anchor, expected_uid, &parts)?;
        let parent_fd = parent_owned.as_ref().map_or_else(|| anchor.raw(), OwnedFd::raw);
        let file = openat(Some(parent_fd), leaf, file_flags(), Mode::empty())
            .map(OwnedFd)
            .map_err(map_open_errno)?;
        let (before, file_type) = fd_facts(file.raw())?;
        validate_leaf_facts(before, file_type, expected_uid, max_bytes)?;

        let mut bytes = Vec::with_capacity(usize::try_from(before.length).unwrap_or(0).min(max_bytes));
        let mut scratch = [0_u8; 8 * 1_024];
        loop {
            match read(file.raw(), &mut scratch) {
                Ok(0) => break,
                Ok(n) => {
                    if bytes.len().saturating_add(n) > max_bytes {
                        return Err(FileVerifyError::TooLarge);
                    }
                    bytes.extend_from_slice(&scratch[..n]);
                }
                Err(Errno::EINTR) => {}
                Err(_) => return Err(FileVerifyError::Io),
            }
        }

        let (after, after_type) = fd_facts(file.raw())?;
        if after != before
            || after_type != file_type
            || u64::try_from(bytes.len()).unwrap_or(u64::MAX) != before.length
        {
            return Err(FileVerifyError::ChangedDuringRead);
        }

        // Fresh anchored lookup must still resolve to the exact same (dev, ino).
        let fresh = openat(Some(parent_fd), leaf, file_flags(), Mode::empty())
            .map(OwnedFd)
            .map_err(map_open_errno)?;
        let (fresh_facts, _) = fd_facts(fresh.raw())?;
        if fresh_facts.device != before.device || fresh_facts.inode != before.inode {
            return Err(FileVerifyError::ChangedDuringRead);
        }

        Ok((before, bytes))
    }

    fn validate_leaf_facts(
        facts: OpenedFileFacts,
        file_type: SFlag,
        expected_uid: u32,
        max_bytes: usize,
    ) -> Result<(), FileVerifyError> {
        if !file_type.contains(SFlag::S_IFREG) {
            return Err(FileVerifyError::NotRegularFile);
        }
        if facts.uid != expected_uid {
            return Err(FileVerifyError::UnexpectedOwner);
        }
        if facts.mode & 0o002 != 0 {
            return Err(FileVerifyError::UntrustedPermissions);
        }
        if facts.nlink != 1 {
            return Err(FileVerifyError::HardLinked);
        }
        if facts.length > u64::try_from(max_bytes).unwrap_or(u64::MAX) {
            return Err(FileVerifyError::TooLarge);
        }
        Ok(())
    }

    fn verify_manifest_uuid(
        anchor: &OwnedFd,
        expected_uid: u32,
        expected: WorkspaceId,
    ) -> Result<(), FileVerifyError> {
        let (_, bytes) = open_and_verify_leaf(
            anchor,
            expected_uid,
            Path::new(WORKSPACE_MANIFEST_REL),
            MAX_MANIFEST_BYTES,
        )
        .map_err(|_| FileVerifyError::WorkspaceMismatch)?;
        let manifest: WorkspaceManifest =
            serde_json::from_slice(&bytes).map_err(|_| FileVerifyError::WorkspaceMismatch)?;
        if manifest.workspace_id() != expected {
            return Err(FileVerifyError::WorkspaceMismatch);
        }
        Ok(())
    }

    pub(super) fn verify_workspace_files_unix(
        workspace_root: &Path,
        expected_workspace_id: Option<WorkspaceId>,
        specs: &[(&Path, &[u8])],
    ) -> Result<VerifiedInputs, FileVerifyError> {
        let (canonical_root, anchor, root_device, root_inode, expected_uid) =
            open_canonical_anchor(workspace_root)?;
        if let Some(expected_id) = expected_workspace_id {
            verify_manifest_uuid(&anchor, expected_uid, expected_id)?;
        }
        let mut files = BTreeMap::new();
        for &(relative, expected_bytes) in specs {
            let (facts, bytes) =
                open_and_verify_leaf(&anchor, expected_uid, relative, MAX_LIFECYCLE_FILE_BYTES)?;
            if bytes.as_slice() != expected_bytes {
                return Err(FileVerifyError::ContentMismatch);
            }
            files.insert(
                relative.to_path_buf(),
                VerifiedFile {
                    relative_path: relative.to_path_buf(),
                    facts,
                    bytes,
                },
            );
        }
        Ok(VerifiedInputs {
            canonical_root,
            root_device,
            root_inode,
            expected_workspace_id,
            files,
        })
    }

    pub(super) fn recheck_unix(inputs: &VerifiedInputs) -> Result<(), FileVerifyError> {
        let (canonical, anchor, dev, ino, expected_uid) =
            open_canonical_anchor(&inputs.canonical_root)?;
        if canonical != inputs.canonical_root
            || dev != inputs.root_device
            || ino != inputs.root_inode
        {
            return Err(FileVerifyError::WorkspaceMismatch);
        }
        if let Some(expected_id) = inputs.expected_workspace_id {
            verify_manifest_uuid(&anchor, expected_uid, expected_id)?;
        }
        for (relative, recorded) in &inputs.files {
            let parts = parse_relative_components(relative)?;
            let (parent_owned, leaf) = walk_to_parent(&anchor, expected_uid, &parts)?;
            let parent_fd = parent_owned.as_ref().map_or_else(|| anchor.raw(), OwnedFd::raw);
            let file = openat(Some(parent_fd), leaf, file_flags(), Mode::empty())
                .map(OwnedFd)
                .map_err(map_open_errno)?;
            let (facts, file_type) = fd_facts(file.raw())?;
            validate_leaf_facts(facts, file_type, expected_uid, MAX_LIFECYCLE_FILE_BYTES)?;
            if facts != recorded.facts {
                return Err(FileVerifyError::ChangedDuringRead);
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
use unix_impl::{recheck_unix, verify_workspace_files_unix};

/// Maximum size for a native frontend configuration/profile file read during launch preparation.
const MAX_CONFIG_FILE_BYTES: usize = 4 * 1024 * 1024;

/// Read a native configuration/profile file without following a final symlink or blocking on a
/// FIFO/device, bounded by the shared launch preparation `budget` and `cancel` token.
///
/// Returns `Ok(None)` when the path does not exist (`ENOENT`), and rejects symlinks (`ELOOP`),
/// non-regular files (FIFOs, directories, sockets), oversize files, cancelled tokens, or expired
/// budgets without blocking.
pub(crate) fn read_regular_file_bounded(
    path: &Path,
    budget: crate::agent::command_probe::Budget,
    cancel: &crate::agent::command_probe::CancelToken,
) -> Result<Option<Vec<u8>>, String> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    use std::time::Instant;

    if cancel.is_cancelled() {
        return Err("cancelled".to_owned());
    }
    if Instant::now() >= budget.effective_end() {
        return Err("preparation deadline exceeded".to_owned());
    }

    let flags = nix::fcntl::OFlag::O_NOFOLLOW
        .union(nix::fcntl::OFlag::O_NONBLOCK)
        .union(nix::fcntl::OFlag::O_CLOEXEC)
        .bits();
    let mut file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("open {}: {error}", path.display())),
    };

    let metadata = file
        .metadata()
        .map_err(|error| format!("stat {}: {error}", path.display()))?;
    if !metadata.file_type().is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if metadata.len() > MAX_CONFIG_FILE_BYTES as u64 {
        return Err(format!("{} exceeds maximum allowed size", path.display()));
    }

    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if cancel.is_cancelled() {
            return Err("cancelled".to_owned());
        }
        if Instant::now() >= budget.effective_end() {
            return Err("preparation deadline exceeded".to_owned());
        }
        match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if out.len().saturating_add(n) > MAX_CONFIG_FILE_BYTES {
                    return Err(format!("{} exceeds maximum allowed size", path.display()));
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                return Err(format!("read {} would block", path.display()));
            }
            Err(error) => return Err(format!("read {}: {error}", path.display())),
        }
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests;
