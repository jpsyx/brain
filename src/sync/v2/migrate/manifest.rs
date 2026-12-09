//! The legacy workspace manifest (plan unit M6.2, design 5, C21).
//!
//! Every runner start of a v2 workspace, whatever its mode, makes the
//! legacy remote manifest require `SYNC_ENGINE_VERSION` before the engine
//! opens, so a Mac still on an older Brain refuses to sync beside the new
//! engine. A first raise happens before anything is written under the
//! store's prefix.
//!
//! The Mac that raises keeps the manifest exactly as it found it, the
//! pre-raise manifest, in two copies a downgrade reads; both are refreshed
//! at every raise (M7.6 B3), so a rollback can be repeated:
//!
//! 1. A manifest that already requires the new engine is left alone, and
//!    no copy is written.
//! 2. A re-raise (the store holds a copy: a downgrade restored the manifest
//!    since) overwrites the store's copy with the pre-raise manifest first,
//!    and reads it back.
//! 3. The kept copy, `<state_dir>/legacy-manifest.json`, is replaced with
//!    the pre-raise manifest.
//! 4. The manifest is written back with its minimum raised, then read back.
//! 5. A first raise saves the pre-raise manifest in the store only now:
//!    nothing is written under the store's prefix before it (C21).
//!
//! Nothing else in the legacy tree is written. Runs in the runner, which no
//! Brain surface waits for.

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail, ensure};
use brain_sync::remote::{JobId, JobState, PutMode, Remote, RemoteError};

use crate::startup_migration::SYNC_ENGINE_VERSION;
use crate::sync::v2::remote::{LEGACY_MANIFEST, WORKSPACE_MANIFEST};
use crate::workspace::{WorkspaceId, WorkspaceManifest};
use brain_sync::durable::SyncDurably as _;

/// How long one manifest transfer may take.
const JOB_LIMIT: Duration = Duration::from_secs(120);
const JOB_POLL: Duration = Duration::from_millis(50);

/// What a runner start found of the legacy manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Raise {
    /// The legacy tree has no workspace manifest.
    Absent,
    /// It was lower and is raised now; the manifest found is kept and saved.
    Raised,
    /// It already required this minimum version or a later one.
    Already { minimum: String },
}

/// Raises the legacy remote manifest when it is lower than
/// `SYNC_ENGINE_VERSION`, and says what it found.
///
/// # Errors
///
/// When the remote cannot be read or written, or the manifest is invalid or
/// names another workspace. A failure before the first write changes
/// nothing. A raise that fails leaves behind the copies refreshed before it
/// (a re-raise's store copy and the kept copy), equal to the unraised
/// remote, so a downgrade finds nothing to restore. A first raise whose
/// store save fails leaves the remote raised with only the kept copy, which
/// genesis's recovery saves in the store.
pub fn ensure_raised(
    remote: &dyn Remote,
    state_dir: &Path,
    workspace: WorkspaceId,
) -> Result<Raise> {
    if remote
        .stat_legacy(WORKSPACE_MANIFEST)
        .context("looking for the legacy workspace manifest")?
        .is_none()
    {
        return Ok(Raise::Absent);
    }
    fs::create_dir_all(state_dir).with_context(|| format!("creating {}", state_dir.display()))?;
    let current = fetch(remote, state_dir)?;
    let manifest = parse(&current, workspace, "the legacy remote workspace manifest")?;
    if manifest.requires_at_least(SYNC_ENGINE_VERSION) {
        return Ok(Raise::Already {
            minimum: manifest.minimum_brain_version().to_owned(),
        });
    }
    let re_raise = remote
        .stat(LEGACY_MANIFEST)
        .context("looking for the saved legacy workspace manifest")?
        .is_some();
    if re_raise {
        refresh_in_store(remote, state_dir, &current)?;
    }
    write_private(&state_dir.join(LEGACY_MANIFEST), &current)?;
    raise(remote, state_dir, &manifest)?;
    if !re_raise {
        refresh_in_store(remote, state_dir, &current)?;
    }
    Ok(Raise::Raised)
}

/// Step 4: the manifest with its minimum raised, written and read back.
fn raise(remote: &dyn Remote, state_dir: &Path, manifest: &WorkspaceManifest) -> Result<()> {
    let raised = manifest
        .with_minimum_brain_version(SYNC_ENGINE_VERSION)
        .context("raising the legacy workspace manifest's minimum Brain version")?;
    let mut bytes = serde_json::to_vec_pretty(&raised)?;
    bytes.push(b'\n');
    let file = scratch(state_dir, "raised");
    write_private(&file, &bytes)?;
    let written = remote
        .start_put_legacy(&file, WORKSPACE_MANIFEST)
        .map_err(anyhow::Error::from)
        .and_then(|job| finish(remote, job, "writing the raised legacy workspace manifest"));
    let _ = fs::remove_file(&file);
    written?;
    let back = fetch(remote, state_dir)?;
    ensure!(
        back == bytes,
        "the legacy remote workspace manifest differs from the raised one just written"
    );
    Ok(())
}

/// Puts `bytes` in the store as `legacy-manifest.json`, replacing what it
/// holds, and reads it back.
fn refresh_in_store(remote: &dyn Remote, state_dir: &Path, bytes: &[u8]) -> Result<()> {
    let file = scratch(state_dir, "saving");
    write_private(&file, bytes)?;
    let saved = remote
        .start_put(&file, LEGACY_MANIFEST, PutMode::Overwrite)
        .map_err(anyhow::Error::from)
        .and_then(|job| {
            finish(
                remote,
                job,
                "saving the legacy workspace manifest in the sync store",
            )
        });
    let _ = fs::remove_file(&file);
    saved?;
    ensure!(
        fetch_saved(remote, state_dir)?.as_deref() == Some(bytes),
        "the sync store's {LEGACY_MANIFEST} differs from the copy just saved"
    );
    Ok(())
}

/// Saves the kept copy as the store's `legacy-manifest.json` when the store
/// holds none: genesis's recovery after a first raise that stopped before
/// saving. A copy already there is never replaced, since this Mac's kept
/// copy can be older than one another Mac saved since; a put that finds one
/// written meanwhile keeps it.
pub(super) fn save_if_absent(remote: &dyn Remote, kept: &Path) -> Result<()> {
    if remote.stat(LEGACY_MANIFEST)?.is_some() {
        return Ok(());
    }
    let saved = remote
        .start_put(kept, LEGACY_MANIFEST, PutMode::Immutable)
        .map_err(anyhow::Error::from)
        .and_then(|job| {
            finish(
                remote,
                job,
                "saving the legacy workspace manifest in the sync store",
            )
        });
    match saved {
        Err(error) if matches!(error.downcast_ref(), Some(RemoteError::Immutable(_))) => Ok(()),
        result => result,
    }
}

/// The copy an earlier attempt saved in the store, if any.
pub(super) fn fetch_saved(remote: &dyn Remote, state_dir: &Path) -> Result<Option<Vec<u8>>> {
    if remote.stat(LEGACY_MANIFEST)?.is_none() {
        return Ok(None);
    }
    let dest = scratch(state_dir, "saved");
    let fetched = remote
        .start_get(LEGACY_MANIFEST, &dest)
        .map_err(anyhow::Error::from)
        .and_then(|job| finish(remote, job, "reading the saved legacy workspace manifest"))
        .and_then(|()| fs::read(&dest).with_context(|| format!("reading {}", dest.display())));
    let _ = fs::remove_file(&dest);
    fetched.map(Some)
}

/// The legacy remote manifest's bytes.
fn fetch(remote: &dyn Remote, state_dir: &Path) -> Result<Vec<u8>> {
    let dest = scratch(state_dir, "fetched");
    let fetched = remote
        .start_get_legacy(WORKSPACE_MANIFEST, &dest)
        .map_err(anyhow::Error::from)
        .and_then(|job| finish(remote, job, "reading the legacy workspace manifest"))
        .and_then(|()| fs::read(&dest).with_context(|| format!("reading {}", dest.display())));
    let _ = fs::remove_file(&dest);
    fetched
}

pub(super) fn parse(bytes: &[u8], workspace: WorkspaceId, what: &str) -> Result<WorkspaceManifest> {
    let manifest = WorkspaceManifest::parse(bytes, env!("CARGO_PKG_VERSION"))
        .with_context(|| format!("{what} is invalid"))?;
    ensure!(
        manifest.workspace_id() == workspace,
        "{what} belongs to workspace {}, not {workspace}; nothing was changed",
        manifest.workspace_id()
    );
    Ok(manifest)
}

pub(super) fn read_kept(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

/// Writes `bytes` to `path` readable by its owner only, replacing it
/// whole.
pub(super) fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let part = path.with_extension("json.part");
    let written = (|| -> std::io::Result<()> {
        let _ = fs::remove_file(&part);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&part)?;
        file.write_all(bytes)?;
        file.sync_durably()?;
        fs::rename(&part, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&part);
    }
    written.with_context(|| format!("writing {}", path.display()))
}

pub(super) fn scratch(state_dir: &Path, purpose: &str) -> PathBuf {
    state_dir.join(format!(
        "legacy-manifest-{purpose}-{}.tmp",
        uuid::Uuid::new_v4().simple()
    ))
}

/// Polls `job` until it ends, for up to two minutes.
pub(super) fn finish(remote: &dyn Remote, job: JobId, what: &str) -> Result<()> {
    let deadline = Instant::now() + JOB_LIMIT;
    loop {
        match remote.job(job).with_context(|| what.to_owned())? {
            JobState::Done => return Ok(()),
            JobState::Failed(text) => bail!("{what}: {text}"),
            JobState::Running { .. } if Instant::now() >= deadline => {
                let _ = remote.cancel(job);
                bail!("{what}: no answer within {JOB_LIMIT:?}");
            }
            JobState::Running { .. } => thread::sleep(JOB_POLL),
        }
    }
}
