//! Genesis, Brain's part (plan unit M6.2, design 5).
//!
//! By the time it runs, `manifest::ensure_raised` has raised a legacy
//! manifest that was lower, keeping the manifest it found. A manifest that
//! already required the new engine needs its original found: the copy this
//! Mac kept, or else the store's, taken back into the state directory. With
//! neither, a legacy tree that holds nothing outside `.config/` is a bucket
//! `brain sync setup` just wrote its manifest into, and the store is built
//! as a fresh one. A populated tree means a migration lost the only copy
//! of its original: the runner refuses, as nothing could roll it back
//! (`docs/decisions.md`). Legacy conflict copies are tidied first (M6.4).

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use brain_sync::remote::{JobState, Remote};

use super::legacy_copies;
use super::manifest::{Raise, fetch_saved, parse, read_kept, save_if_absent, write_private};
use crate::sync::v2::remote::LEGACY_MANIFEST;
use crate::workspace::WorkspaceId;

/// How long telling a populated legacy tree from a new setup may take; a
/// tree that takes longer to list is populated.
const LIST_LIMIT: Duration = Duration::from_secs(120);
const LIST_POLL: Duration = Duration::from_millis(100);

/// True when the store is built by migrating the legacy tree: an original
/// legacy manifest is kept. False for a new setup's bucket.
///
/// # Errors
///
/// When the remote cannot be read or written; when a copy is invalid or
/// names another workspace; when a populated legacy tree's manifest already
/// requires the new engine and no original exists.
pub fn prepare(
    remote: &dyn Remote,
    root: &Path,
    state_dir: &Path,
    workspace: WorkspaceId,
    raise: &Raise,
) -> Result<bool> {
    legacy_copies::tidy(root, state_dir)?;
    let minimum = match raise {
        Raise::Raised => return Ok(true),
        Raise::Absent => return Ok(false),
        Raise::Already { minimum } => minimum,
    };
    let kept = state_dir.join(LEGACY_MANIFEST);
    if let Some(original) = read_kept(&kept)? {
        parse(&original, workspace, "the kept legacy workspace manifest")?;
        save_if_absent(remote, &kept)?;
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
    if populated(remote)? {
        bail!(
            "the legacy remote workspace manifest already requires Brain {minimum}, and no copy of its original exists, neither at {} nor as {LEGACY_MANIFEST} in the sync store; finish the migration on the Mac that started it",
            kept.display()
        );
    }
    crate::logging::log(format!(
        "sync runner: the legacy workspace manifest already requires Brain {minimum} and the legacy tree holds nothing else; building a fresh store"
    ));
    Ok(false)
}

/// True when the legacy tree holds a file outside `.config/`, where a new
/// setup keeps its manifest and ownership claims.
fn populated(remote: &dyn Remote) -> Result<bool> {
    let job = remote.start_list_legacy()?;
    let deadline = Instant::now() + LIST_LIMIT;
    loop {
        match remote.job(job)? {
            JobState::Done => break,
            JobState::Failed(text) => bail!("listing the legacy tree: {text}"),
            JobState::Running { .. } if Instant::now() >= deadline => {
                let _ = remote.cancel(job);
                return Ok(true);
            }
            JobState::Running { .. } => thread::sleep(LIST_POLL),
        }
    }
    Ok(remote
        .legacy_listing(job)?
        .iter()
        .any(|entry| !entry.key.starts_with(".config/")))
}
