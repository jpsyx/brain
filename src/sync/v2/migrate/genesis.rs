//! Genesis, Brain's part (plan unit M6.2, design 5, C21).
//!
//! Before the engine opens on the first Mac, keep the legacy workspace
//! manifest and raise its minimum Brain version, so a Mac still on an older
//! Brain refuses to sync before anything is written under the store's prefix.
//!
//! 1. Legacy conflict copies are tidied first (M6.4).
//! 2. The legacy remote manifest is fetched and kept unchanged at
//!    `<state_dir>/legacy-manifest.json`, which a downgrade falls back to.
//! 3. It is written back with its minimum raised to `SYNC_ENGINE_VERSION`,
//!    then read back.
//! 4. The kept copy is stored as `legacy-manifest.json` in the store,
//!    immutably.
//!
//! Each step is skipped when an earlier attempt did it. A remote manifest
//! that already requires `SYNC_ENGINE_VERSION` or later needs no raise: an
//! older Brain refuses it already. Its original is the copy this Mac kept,
//! or else the store's, taken back into the state directory. With neither,
//! no original exists anywhere: the manifest was written by a Brain that
//! requires the new engine, as `brain sync setup` writes one into an empty
//! bucket (or a lost state directory took the only copy, which failing
//! would not bring back). Nothing is kept or saved then, and the store is
//! built as a fresh one. Nothing else in the legacy tree is written. Runs in
//! the runner, which no Brain surface waits for.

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

/// How long one manifest transfer may take.
const JOB_LIMIT: Duration = Duration::from_secs(120);
const JOB_POLL: Duration = Duration::from_millis(50);

/// Steps 2 to 4. True when an original manifest is kept, so the store is
/// built by migrating the legacy tree; false when none exists anywhere.
///
/// # Errors
///
/// When the remote cannot be read or written; when the legacy manifest or
/// a saved copy is invalid or names another workspace; when the store holds
/// another copy than the one kept.
pub fn prepare(remote: &dyn Remote, state_dir: &Path, workspace: WorkspaceId) -> Result<bool> {
    fs::create_dir_all(state_dir).with_context(|| format!("creating {}", state_dir.display()))?;
    let current = fetch(remote, state_dir)?;
    let manifest = parse(&current, workspace, "the legacy remote workspace manifest")?;
    let kept = state_dir.join(LEGACY_MANIFEST);
    if !manifest.requires_at_least(SYNC_ENGINE_VERSION) {
        write_private(&kept, &current)?;
        raise(remote, state_dir, &manifest)?;
        save_in_store(remote, &kept)?;
        return Ok(true);
    }
    if let Some(original) = read_kept(&kept)? {
        parse(&original, workspace, "the kept legacy workspace manifest")?;
        save_in_store(remote, &kept)?;
        return Ok(true);
    }
    if let Some(saved) = fetch_saved(remote, state_dir)? {
        parse(
            &saved,
            workspace,
            "the legacy workspace manifest saved in the store",
        )?;
        write_private(&kept, &saved)?;
        return Ok(true);
    }
    crate::logging::log(format!(
        "sync runner: the legacy workspace manifest already requires Brain {} and no original exists; building a fresh store",
        manifest.minimum_brain_version()
    ));
    Ok(false)
}

/// Step 3: the manifest with its minimum raised, written and read back.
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

/// Step 4.
fn save_in_store(remote: &dyn Remote, kept: &Path) -> Result<()> {
    let job = remote.start_put(kept, LEGACY_MANIFEST, PutMode::Immutable)?;
    match finish(
        remote,
        job,
        "saving the legacy workspace manifest in the sync store",
    ) {
        Err(error) if matches!(error.downcast_ref(), Some(RemoteError::Immutable(_))) => bail!(
            "the sync store already holds a different {LEGACY_MANIFEST} than the copy kept at {}",
            kept.display()
        ),
        result => result,
    }
}

/// The copy an earlier attempt saved in the store, if any.
fn fetch_saved(remote: &dyn Remote, state_dir: &Path) -> Result<Option<Vec<u8>>> {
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

fn parse(bytes: &[u8], workspace: WorkspaceId, what: &str) -> Result<WorkspaceManifest> {
    let manifest = WorkspaceManifest::parse(bytes, env!("CARGO_PKG_VERSION"))
        .with_context(|| format!("{what} is invalid"))?;
    ensure!(
        manifest.workspace_id() == workspace,
        "{what} belongs to workspace {}, not {workspace}; nothing was changed",
        manifest.workspace_id()
    );
    Ok(manifest)
}

fn read_kept(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

/// Writes `bytes` to `path` readable by its owner only, replacing it
/// whole.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let part = path.with_extension("json.part");
    let written = (|| -> std::io::Result<()> {
        let _ = fs::remove_file(&part);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&part)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&part, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&part);
    }
    written.with_context(|| format!("writing {}", path.display()))
}

fn scratch(state_dir: &Path, purpose: &str) -> PathBuf {
    state_dir.join(format!(
        "legacy-manifest-{purpose}-{}.tmp",
        uuid::Uuid::new_v4().simple()
    ))
}

/// Polls `job` until it ends.
fn finish(remote: &dyn Remote, job: JobId, what: &str) -> Result<()> {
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
