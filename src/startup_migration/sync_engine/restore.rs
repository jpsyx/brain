//! Putting the legacy workspace manifest back on a downgrade (plan unit M6.1).
//!
//! Genesis keeps an unchanged copy of the legacy remote manifest in the
//! state directory, raises the manifest's minimum Brain version so a Mac
//! still on an older Brain refuses to sync, then saves the copy in the store
//! (M6.2). A downgrade writes that copy back, from the store or else from the
//! state directory, unless the remote already holds exactly it. With no copy
//! at all, a remote manifest whose minimum is the engine's version or later
//! stops the workspace's downgrade when the legacy engine synced its bucket:
//! every downgrade target is older, so unbinding would leave an older Brain
//! refused. A bucket holding nothing but `.config/` and the store is one
//! `brain sync setup` set up under the new engine (M6 review): it has no
//! original, and its remote stays as it is. Absence is only ever concluded
//! from a listing that succeeded, and anything the remote cannot answer
//! stops the workspace's downgrade.

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail, ensure};

use super::super::version::Version;
use crate::sync::config::SyncConfig;
use crate::sync::v2::remote::{LEGACY_MANIFEST, WORKSPACE_MANIFEST, join, roots, v2_path};
use crate::workspace::{WorkspaceId, WorkspaceManifest, WorkspaceName};

/// rclone's exit codes for a missing directory and a missing file.
const NOT_FOUND: [i32; 2] = [3, 4];

/// What a workspace's remote needs on a downgrade.
pub(super) enum Restore {
    /// Nothing to put back, or the remote already holds it.
    Nothing,
    /// The saved legacy manifest goes back.
    Write(Write),
    /// The new engine set the workspace up and the legacy engine never
    /// synced it: there is no original, and the remote stays as it is.
    NewEngineOnly,
}

/// One remote manifest to write back.
pub(super) struct Write {
    env: Vec<(String, String)>,
    target: String,
    bytes: Vec<u8>,
}

/// What `name`'s remote needs. Reads only.
///
/// # Errors
///
/// When the remote cannot be reached; when the saved copy is unreadable,
/// invalid or names another workspace; when no copy exists but the remote
/// manifest of a bucket the legacy engine synced was raised.
pub(super) fn plan(
    name: &WorkspaceName,
    id: WorkspaceId,
    state: &Path,
    sync: &SyncConfig,
) -> Result<Restore> {
    let roots = roots(sync);
    let env = roots.remote.env;
    let saved = match read_saved(name, &env, &roots.store)? {
        Some(bytes) => Some(bytes),
        None => read_kept(state)?,
    };
    let target = join(&roots.legacy, WORKSPACE_MANIFEST);
    let current = rclone(&env, &["cat", &target]);
    if !current.success && !current.not_found() {
        return Err(unreachable(name, &current.stderr));
    }
    let current = (current.success && !blank(&current.stdout)).then_some(current.stdout);
    let Some(saved) = saved else {
        match &current {
            Some(current) if raised(name, current)? => {}
            _ => return Ok(Restore::Nothing),
        }
        if set_up_by_new_engine(name, &env, &roots.legacy, &v2_path(sync))? {
            return Ok(Restore::NewEngineOnly);
        }
        bail!(
            "{}: the remote workspace manifest requires the new sync engine's Brain, and there is no saved copy of the legacy one to put back (neither {LEGACY_MANIFEST} in the sync store nor in {}). The Mac that built the store keeps it as sync-v2/{LEGACY_MANIFEST} in that workspace's cache directory; copy it into the sync store as {LEGACY_MANIFEST}",
            name.as_str(),
            state.display()
        );
    };
    let manifest =
        WorkspaceManifest::parse(&saved, env!("CARGO_PKG_VERSION")).with_context(|| {
            format!(
                "{}: the saved copy of the legacy workspace manifest is invalid",
                name.as_str()
            )
        })?;
    ensure!(
        manifest.workspace_id() == id,
        "{}: the saved copy of the legacy workspace manifest belongs to workspace {}, not {id}",
        name.as_str(),
        manifest.workspace_id()
    );
    if current.as_deref() == Some(saved.as_slice()) {
        return Ok(Restore::Nothing);
    }
    Ok(Restore::Write(Write {
        env,
        target,
        bytes: saved,
    }))
}

/// True when the legacy root holds nothing but `.config/` and the store:
/// the bucket `brain sync setup` wrote its manifest into under the new
/// engine, which no legacy sync ever filled (genesis's fresh-store rule).
fn set_up_by_new_engine(
    name: &WorkspaceName,
    env: &[(String, String)],
    legacy: &str,
    store: &str,
) -> Result<bool> {
    let listing = rclone(env, &["lsf", legacy]);
    if listing.not_found() {
        return Ok(true);
    }
    if !listing.success {
        return Err(unreachable(name, &listing.stderr));
    }
    let store = format!("{store}/");
    Ok(String::from_utf8_lossy(&listing.stdout)
        .lines()
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .all(|entry| entry == ".config/" || entry == store))
}

/// Writes `write`'s manifest and reads it back.
///
/// # Errors
///
/// When the remote cannot be reached or does not hold the bytes afterwards.
pub(super) fn apply(name: &WorkspaceName, write: &Write) -> Result<()> {
    let file = std::env::temp_dir().join(format!(
        "brain-legacy-manifest-{}.json",
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut handle = options
            .open(&file)
            .with_context(|| format!("create {}", file.display()))?;
        handle
            .write_all(&write.bytes)
            .and_then(|()| handle.sync_all())
            .with_context(|| format!("write {}", file.display()))?;
        let source = file.to_string_lossy();
        let copied = rclone(
            &write.env,
            &["copyto", &source, &write.target, "--ignore-times"],
        );
        if !copied.success {
            return Err(unreachable(name, &copied.stderr));
        }
        let read = rclone(&write.env, &["cat", &write.target]);
        if !read.success {
            return Err(unreachable(name, &read.stderr));
        }
        ensure!(
            read.stdout == write.bytes,
            "{}: the remote workspace manifest differs from the one just restored",
            name.as_str()
        );
        Ok(())
    })();
    let _ = std::fs::remove_file(&file);
    result
}

/// The copy genesis keeps in the state directory, or `None` when there is
/// none.
fn read_kept(state: &Path) -> Result<Option<Vec<u8>>> {
    let path = state.join(LEGACY_MANIFEST);
    match std::fs::read(&path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

/// True when the remote manifest's minimum is the sync engine's version or
/// later, which only genesis sets on a workspace older Brains synced.
fn raised(name: &WorkspaceName, manifest: &[u8]) -> Result<bool> {
    let minimum = serde_json::from_slice::<serde_json::Value>(manifest)
        .ok()
        .and_then(|value| {
            value
                .get("minimum_brain_version")?
                .as_str()
                .map(str::to_owned)
        })
        .and_then(|minimum| Version::parse(&minimum).ok())
        .with_context(|| {
            format!(
                "{}: the remote workspace manifest has no readable minimum Brain version",
                name.as_str()
            )
        })?;
    Ok(minimum >= super::super::SYNC_ENGINE)
}

fn blank(bytes: &[u8]) -> bool {
    bytes.iter().all(u8::is_ascii_whitespace)
}

/// The saved manifest's bytes, or `None` when a listing of the store shows
/// there is none.
fn read_saved(
    name: &WorkspaceName,
    env: &[(String, String)],
    store: &str,
) -> Result<Option<Vec<u8>>> {
    let read = rclone(env, &["cat", &join(store, LEGACY_MANIFEST)]);
    if read.success && !blank(&read.stdout) {
        return Ok(Some(read.stdout));
    }
    let listing = rclone(env, &["lsf", store, "--files-only"]);
    if listing.not_found() {
        return Ok(None);
    }
    if !listing.success {
        return Err(unreachable(name, &listing.stderr));
    }
    let listed = String::from_utf8_lossy(&listing.stdout)
        .lines()
        .any(|line| line.trim() == LEGACY_MANIFEST);
    if listed {
        bail!(
            "{}: the sync store lists its saved workspace manifest but it could not be read ({})",
            name.as_str(),
            read.stderr.trim()
        );
    }
    Ok(None)
}

fn unreachable(name: &WorkspaceName, stderr: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "{}: the downgrade needs the network to restore the remote workspace manifest, and the remote could not be reached ({})",
        name.as_str(),
        stderr.trim()
    )
}

struct Output {
    success: bool,
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
}

impl Output {
    fn not_found(&self) -> bool {
        self.code.is_some_and(|code| NOT_FOUND.contains(&code))
    }
}

fn rclone(env: &[(String, String)], args: &[&str]) -> Output {
    crate::logging::log(format!(
        "spawn rclone downgrade args={args:?} env_keys={}",
        env.len()
    ));
    let output = Command::new("rclone")
        .args(args)
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .output();
    match output {
        Ok(output) => Output {
            success: output.status.success(),
            code: output.status.code(),
            stdout: output.stdout,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        },
        Err(error) => Output {
            success: false,
            code: None,
            stdout: Vec::new(),
            stderr: error.to_string(),
        },
    }
}
