//! The daemon's unix socket (C13): a private directory under the system
//! temp directory, and the cleanup of a daemon a crashed owner left on it.

use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Instant;

use serde_json::json;
use sha2::{Digest as _, Sha256};

use super::{POLL, QUIT, READY, http};
use crate::model::Digest;
use crate::remote::RemoteError;

/// The longest socket path used. macOS allows 104 bytes.
const SOCKET_LIMIT: usize = 100;

/// `<temp>/brain-rcd-<16 hex>/rcd.sock`, the hex from the state directory, or
/// under `/tmp` when that path would be too long.
pub(super) fn socket_path(temp: &Path, state_dir: &Path) -> PathBuf {
    let digest = Digest(Sha256::digest(state_dir.as_os_str().as_bytes()).into()).to_string();
    let hex = &digest[..16];
    let tail = Path::new(&format!("brain-rcd-{hex}")).join("rcd.sock");
    let path = temp.join(&tail);
    if path.as_os_str().len() <= SOCKET_LIMIT {
        path
    } else {
        Path::new("/tmp").join(tail)
    }
}

/// Asks a daemon that bound `socket` while still starting to quit once it
/// answers, and waits until it has removed the socket. Gives up after
/// `READY`, as a start would.
pub(super) fn quit_late_daemon(socket: &Path) {
    let deadline = Instant::now() + READY;
    while fs::symlink_metadata(socket).is_ok() && Instant::now() < deadline {
        if http::post(socket, "core/quit", &json!({})).is_ok() {
            let quit_by = Instant::now() + QUIT;
            while fs::symlink_metadata(socket).is_ok() && Instant::now() < quit_by {
                thread::sleep(POLL);
            }
            return;
        }
        thread::sleep(POLL);
    }
}

/// Creates the socket's private directory, or accepts an existing one with mode
/// 0700 and the expected owner, asks a daemon still listening on a leftover
/// socket to quit, and removes the socket.
pub(super) fn prepare_socket_dir(socket: &Path, owner: u32) -> Result<(), RemoteError> {
    let dir = socket.parent().unwrap_or(socket);
    let refuse =
        |why: String| RemoteError::Other(format!("socket directory {}: {why}", dir.display()));
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(refuse(error.to_string())),
    }
    let meta = fs::symlink_metadata(dir).map_err(|error| refuse(error.to_string()))?;
    if !meta.is_dir() || meta.uid() != owner || meta.mode() & 0o777 != 0o700 {
        return Err(refuse(format!(
            "refusing a directory with owner {} and mode {:o}",
            meta.uid(),
            meta.mode() & 0o7777
        )));
    }
    // A daemon whose owner crashed may still listen here: ask it to quit
    // (best effort) so unlinking its socket does not orphan it. It removes
    // its socket as it exits, so wait for that rather than race a new one.
    if fs::symlink_metadata(socket).is_ok() && http::post(socket, "core/quit", &json!({})).is_ok() {
        let deadline = Instant::now() + QUIT;
        while fs::symlink_metadata(socket).is_ok() && Instant::now() < deadline {
            thread::sleep(POLL);
        }
    }
    match fs::remove_file(socket) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(refuse(error.to_string())),
        _ => Ok(()),
    }
}
