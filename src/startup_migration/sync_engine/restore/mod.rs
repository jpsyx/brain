//! Putting the legacy workspace manifest back on a downgrade (plan unit M6.1).
//!
//! Genesis keeps an unchanged copy of the legacy remote manifest in the
//! state directory, raises the manifest's minimum Brain version so a Mac
//! still on an older Brain refuses to sync, then saves the copy in the store
//! (M6.2). A downgrade reads that copy, from the store or else from the
//! state directory, and the remote manifest, then decides with the pure rule
//! of `decide.rs` (M7.6 B3): only a manifest that requires exactly the sync
//! engine's Brain is written, and only the copy's minimum Brain version goes
//! back into it; one below it is never written, and one a newer Brain raised
//! further stops the workspace's downgrade. With no copy at all, a raised
//! remote manifest stops the workspace's downgrade when the legacy engine
//! synced its bucket: every downgrade target is older, so unbinding would
//! leave an older Brain refused. A bucket holding nothing but `.config/` and
//! the store is one `brain sync setup` set up under the new engine (M6
//! review): it has no original, and its remote stays as it is. Absence is
//! only ever concluded from a listing that succeeded, and anything the
//! remote cannot answer stops the workspace's downgrade.

mod decide;

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail, ensure};
use serde_json::Value;

use brain_sync::durable::SyncDurably as _;
use crate::sync::config::SyncConfig;
use crate::sync::v2::remote::{LEGACY_MANIFEST, WORKSPACE_MANIFEST, join, roots, v2_path};
use crate::workspace::{WorkspaceId, WorkspaceManifest, WorkspaceName};
use decide::{Decision, Facts, decide};

/// rclone's exit codes for a missing directory and a missing file.
const NOT_FOUND: [i32; 2] = [3, 4];

/// What a workspace's remote needs on a downgrade.
pub(super) enum Restore {
    /// The remote holds no manifest, or one the engine does not require.
    Nothing,
    /// The saved minimum Brain version goes back.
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
    merged: bool,
}

impl Write {
    /// True when the remote's other fields changed since the upgrade and
    /// are kept.
    pub(super) const fn merged(&self) -> bool {
        self.merged
    }
}

/// What `name`'s remote needs. Reads only.
///
/// # Errors
///
/// When the remote cannot be reached; when the saved copy is unreadable,
/// invalid or names another workspace; when `decide` refuses.
pub(super) fn plan(
    name: &WorkspaceName,
    id: WorkspaceId,
    state: &Path,
    sync: &SyncConfig,
) -> Result<Restore> {
    let roots = roots(sync);
    let env = roots.remote.env;
    let stored = read_saved(name, &env, &roots.store)?;
    let saved_kept = stored.is_none();
    let saved = match stored {
        Some(bytes) => Some(bytes),
        None => read_kept(state)?,
    };
    let saved_kept = saved_kept && saved.is_some();
    let saved_value = saved
        .as_deref()
        .map(|bytes| parse_saved(name, id, bytes))
        .transpose()?;
    let target = join(&roots.legacy, WORKSPACE_MANIFEST);
    let current = rclone(&env, &["cat", &target]);
    if !current.success && !current.not_found() {
        return Err(unreachable(name, &current.stderr));
    }
    let current = (current.success && !blank(&current.stdout))
        .then(|| serde_json::from_slice::<Value>(&current.stdout).unwrap_or(Value::Null));
    let v2_path = v2_path(sync);
    let facts = Facts {
        name: name.as_str(),
        id,
        state,
        v2_path: &v2_path,
        current: current.as_ref(),
        saved: saved_value.as_ref().zip(saved.as_deref()),
        saved_kept,
    };
    match decide(&facts, || {
        set_up_by_new_engine(name, &env, &roots.legacy, &v2_path)
    })? {
        Decision::Nothing => Ok(Restore::Nothing),
        Decision::NewEngineOnly => Ok(Restore::NewEngineOnly),
        Decision::Refuse(reason) => bail!("{reason}"),
        Decision::Write { bytes, merged } => Ok(Restore::Write(Write {
            env,
            target,
            bytes,
            merged,
        })),
    }
}

/// The saved copy as JSON, once it is a valid manifest of workspace `id`.
fn parse_saved(name: &WorkspaceName, id: WorkspaceId, saved: &[u8]) -> Result<Value> {
    let manifest =
        WorkspaceManifest::parse(saved, env!("CARGO_PKG_VERSION")).with_context(|| {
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
    serde_json::from_slice(saved)
        .context("the saved copy of the legacy workspace manifest is not JSON")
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
            .and_then(|()| handle.sync_durably())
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
