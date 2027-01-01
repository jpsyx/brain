//! Streaming SHA-256 identity hashing for resolved executables and forwarders.

use std::{
    fmt::{Debug, Formatter},
    io::{Read as _, Seek as _, SeekFrom},
    os::unix::fs::MetadataExt as _,
    path::Path,
    time::Instant,
};

use sha2::{Digest as _, Sha256};

use crate::agent::command_probe::CancelToken;

const HASH_CHUNK_BYTES: usize = 64 * 1_024;
const MAX_EXECUTABLE_BYTES: u64 = 1_024 * 1_024 * 1_024;
const CHECK_INTERVAL_CHUNKS: usize = 256;

/// Verified regular-file metadata and content digest for a resolved executable or forwarder.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(in crate::agent) struct FileIdentity {
    pub(super) device: u64,
    pub(super) inode: u64,
    pub(super) len: u64,
    pub(super) modified_secs: i64,
    pub(super) modified_nanos: u32,
    pub(super) mode: u32,
    pub(super) sha256: [u8; 32],
}

impl FileIdentity {
    /// Fast stat-level equivalence check against an already-hashed `FileIdentity`.
    #[must_use]
    pub(in crate::agent::preflight) fn matches_metadata(&self, meta: &std::fs::Metadata) -> bool {
        let actual_nanos = u32::try_from(meta.mtime_nsec()).unwrap_or(0);
        meta.is_file()
            && meta.dev() == self.device
            && meta.ino() == self.inode
            && meta.len() == self.len
            && meta.mtime() == self.modified_secs
            && actual_nanos == self.modified_nanos
            && (meta.mode() & 0o7777) == (self.mode & 0o7777)
    }
}

impl Debug for FileIdentity {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FileIdentity")
            .field("len", &self.len)
            .field("mode", &format_args!("{:#o}", self.mode & 0o7777))
            .finish_non_exhaustive()
    }
}

/// Failure while hashing a resolved executable or forwarder script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::agent) enum IdentityError {
    NotFound,
    NotRegularFile,
    TooLarge,
    Changed,
    Cancelled,
    TimedOut,
    Io,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct StatSnapshot {
    device: u64,
    inode: u64,
    len: u64,
    modified_secs: i64,
    modified_nanos: u32,
    mode: u32,
}

impl StatSnapshot {
    fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            len: metadata.len(),
            modified_secs: metadata.mtime(),
            modified_nanos: u32::try_from(metadata.mtime_nsec()).unwrap_or(0),
            mode: metadata.mode(),
        }
    }
}

/// Stream-hash an already-opened regular file descriptor under `deadline` and `cancel`.
pub(in crate::agent) fn hash_open_file_identity(
    file: &mut std::fs::File,
    path: &Path,
    deadline: Instant,
    cancel: &CancelToken,
) -> Result<FileIdentity, IdentityError> {
    check_budget(deadline, cancel)?;
    file.seek(SeekFrom::Start(0)).map_err(|_| IdentityError::Io)?;
    let before_meta = file.metadata().map_err(|_| IdentityError::Io)?;
    if !before_meta.is_file() {
        return Err(IdentityError::NotRegularFile);
    }
    if before_meta.len() > MAX_EXECUTABLE_BYTES {
        return Err(IdentityError::TooLarge);
    }
    let before = StatSnapshot::from_metadata(&before_meta);

    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; HASH_CHUNK_BYTES];
    let mut total: u64 = 0;
    let mut chunks: usize = 0;
    loop {
        if chunks.is_multiple_of(CHECK_INTERVAL_CHUNKS) {
            check_budget(deadline, cancel)?;
        }
        let read = match file.read(&mut buffer) {
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(IdentityError::Io),
        };
        if read == 0 {
            break;
        }
        total = total.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
        if total > MAX_EXECUTABLE_BYTES {
            return Err(IdentityError::TooLarge);
        }
        hasher.update(&buffer[..read]);
        chunks = chunks.saturating_add(1);
    }

    let after_meta = file.metadata().map_err(|_| IdentityError::Io)?;
    if StatSnapshot::from_metadata(&after_meta) != before || total != before.len {
        return Err(IdentityError::Changed);
    }
    let path_meta = std::fs::symlink_metadata(path).map_err(|error| map_io_error(&error))?;
    if path_meta.file_type().is_symlink() {
        return Err(IdentityError::Changed);
    }
    let current = StatSnapshot::from_metadata(&path_meta);
    if current.device != before.device || current.inode != before.inode {
        return Err(IdentityError::Changed);
    }

    Ok(FileIdentity {
        device: before.device,
        inode: before.inode,
        len: before.len,
        modified_secs: before.modified_secs,
        modified_nanos: before.modified_nanos,
        mode: before.mode,
        sha256: hasher.finalize().into(),
    })
}

fn map_io_error(error: &std::io::Error) -> IdentityError {
    if error.kind() == std::io::ErrorKind::NotFound {
        IdentityError::NotFound
    } else {
        IdentityError::Io
    }
}

fn check_budget(deadline: Instant, cancel: &CancelToken) -> Result<(), IdentityError> {
    if cancel.is_cancelled() {
        return Err(IdentityError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(IdentityError::TimedOut);
    }
    Ok(())
}
