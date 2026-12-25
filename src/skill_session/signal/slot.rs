//! TUI-only exclusive slot registration and cross-process locked publication
//! and retirement for skill-session completion signals.

use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use brain_sync::durable::SyncDurably as _;
use fs2::FileExt as _;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{done_dir, done_path, is_token_safe};

/// Outcome of an authorized skill-session completion publication attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishOutcome {
    Recorded,
    Ignored,
    AlreadyRecorded,
}

#[derive(Debug, Serialize, Deserialize)]
struct SlotRecord {
    workspace_id: String,
    token: String,
    generation: u64,
    capability: String,
    retired: bool,
}

#[must_use]
pub(crate) fn slot_path(
    workspace: &crate::workspace::WorkspaceContext,
    token: &str,
) -> Option<PathBuf> {
    is_token_safe(token).then(|| done_dir(workspace).join(format!("{token}.slot")))
}

fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "skill-session directory is not a regular directory",
            ));
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        return Ok(());
    }
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

fn open_existing_slot(path: &Path) -> std::io::Result<Option<File>> {
    match OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn read_slot_record(file: &mut File) -> std::io::Result<Option<SlotRecord>> {
    file.seek(SeekFrom::Start(0))?;
    let mut raw = String::new();
    file.read_to_string(&mut raw)?;
    Ok(serde_json::from_str::<SlotRecord>(raw.trim()).ok())
}

fn same_inode(open_meta: &std::fs::Metadata, path: &Path) -> bool {
    let Ok(path_meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    !path_meta.file_type().is_symlink()
        && path_meta.is_file()
        && open_meta.dev() == path_meta.dev()
        && open_meta.ino() == path_meta.ino()
}

fn is_owner_only_regular(meta: &std::fs::Metadata) -> bool {
    meta.is_file() && (meta.permissions().mode() & 0o777) == 0o600
}

/// Register an exclusive TUI-owned skill-session signal slot before any child
/// can POST.
pub fn register_slot(
    workspace: &crate::workspace::WorkspaceContext,
    token: &str,
    generation: u64,
    capability: &str,
) -> std::io::Result<()> {
    let path = slot_path(workspace, token).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "skill-session token is not a valid slot name",
        )
    })?;
    let dir = done_dir(workspace);
    ensure_private_dir(&dir)?;

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(&path)?;
    let record = SlotRecord {
        workspace_id: workspace.id().to_string(),
        token: token.to_owned(),
        generation,
        capability: capability.to_owned(),
        retired: false,
    };
    let encoded = serde_json::to_string(&record)
        .map_err(|error| std::io::Error::other(format!("slot encode failed: {error}")))?;
    file.write_all(encoded.as_bytes())?;
    file.sync_durably()?;
    Ok(())
}

/// Publish the first valid completion signal for a TUI-registered live slot.
///
/// Never creates the directory or slot file on POST, never overwrites an
/// existing signal file (even if malformed), and revalidates inode, owner-only
/// mode, workspace ID, token, retired flag, and optional capability under the
/// exclusive slot lock.
pub fn publish_authorized(
    workspace: &crate::workspace::WorkspaceContext,
    token: &str,
    capability: Option<&str>,
    require: &[String],
) -> std::io::Result<PublishOutcome> {
    let slot = slot_path(workspace, token).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "skill-session token is not a valid signal name",
        )
    })?;
    let done = done_path(workspace, token).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "skill-session token is not a valid signal name",
        )
    })?;

    let Some(mut slot_file) = open_existing_slot(&slot)? else {
        return Ok(PublishOutcome::Ignored);
    };
    slot_file.lock_exclusive()?;
    let open_meta = slot_file.metadata()?;
    if !is_owner_only_regular(&open_meta) || !same_inode(&open_meta, &slot) {
        return Ok(PublishOutcome::Ignored);
    }
    let Some(record) = read_slot_record(&mut slot_file)? else {
        return Ok(PublishOutcome::Ignored);
    };
    if record.retired
        || record.workspace_id != workspace.id().to_string()
        || record.token != token
        || capability.is_some_and(|cap| record.capability != cap)
    {
        return Ok(PublishOutcome::Ignored);
    }

    // Never overwrite any existing signal file (even if malformed).
    if std::fs::symlink_metadata(&done).is_ok() {
        return Ok(PublishOutcome::AlreadyRecorded);
    }

    let dir = done_dir(workspace);
    let tmp = dir.join(format!(".{token}.{}.tmp", uuid::Uuid::new_v4()));
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    let payload = json!({ "token": token, "require": require, "at": at }).to_string();

    let mut tmp_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(&tmp)?;
    let write_res = tmp_file
        .write_all(payload.as_bytes())
        .and_then(|()| tmp_file.sync_durably());
    drop(tmp_file);
    if let Err(error) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }

    // Atomic no-replace publish via hard_link + unlink temp.
    let link_res = std::fs::hard_link(&tmp, &done);
    let _ = std::fs::remove_file(&tmp);
    match link_res {
        Ok(()) => Ok(PublishOutcome::Recorded),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Ok(PublishOutcome::AlreadyRecorded)
        }
        Err(error) => Err(error),
    }
}

/// Retire a skill-session slot under its exclusive lock: mark `retired = true`
/// in place before unlinking the signal file and slot file so any concurrent
/// waiter holding a pre-opened FD fails revalidation and writes nothing.
pub fn retire_slot(workspace: &crate::workspace::WorkspaceContext, token: &str) {
    let Some(slot) = slot_path(workspace, token) else {
        return;
    };
    let Some(done) = done_path(workspace, token) else {
        return;
    };
    if let Ok(Some(mut slot_file)) = open_existing_slot(&slot)
        && slot_file.lock_exclusive().is_ok()
    {
        if let Ok(Some(mut record)) = read_slot_record(&mut slot_file) {
            record.retired = true;
            if let Ok(encoded) = serde_json::to_string(&record) {
                let _ = slot_file.set_len(0);
                let _ = slot_file.seek(SeekFrom::Start(0));
                let _ = slot_file.write_all(encoded.as_bytes());
                let _ = slot_file.sync_durably();
            }
        }
        if let Err(error) = std::fs::remove_file(&done)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            crate::logging::log(format!("skill session signal unlink failed error={error}"));
        }
        if let Err(error) = std::fs::remove_file(&slot)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            crate::logging::log(format!("skill session slot unlink failed error={error}"));
        }
        return;
    }
    if let Err(error) = std::fs::remove_file(&done)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        crate::logging::log(format!("skill session signal clear failed error={error}"));
    }
}
