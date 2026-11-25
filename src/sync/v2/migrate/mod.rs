//! Moving a workspace to the new store (plan milestone M6, design 5).
//!
//! Every runner start first makes the legacy remote manifest require the
//! new engine (`manifest::ensure_raised`), whatever the mode: a downgrade
//! restores it, and upgrading again must raise it again (C21).
//!
//! The first runner of a ledger chooses its mode before the engine opens
//! (plan unit M6.2, "Which mode"). A ledger that made contact, or whose
//! genesis is done, has nothing to prepare, and an unfinished genesis
//! resumes. On a first contact the remote decides: a store's `format.json`
//! means a join (M6.3), a legacy tree with a workspace manifest means a
//! genesis, and neither means a fresh store the engine creates.

pub mod genesis;
pub mod manifest;
pub mod report;

use std::path::Path;

use anyhow::{Context as _, Result};
use brain_sync::genesis::{GenesisState, LedgerState, forget_listing, ledger_state};
use brain_sync::remote::Remote;

use crate::logging::log;
use crate::sync::v2::remote::WORKSPACE_MANIFEST;
use crate::workspace::WorkspaceId;
use manifest::Raise;

/// What a runner does before its engine's first pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The ledger made contact or finished its genesis.
    Ordinary,
    /// The ledger's genesis is unfinished: the engine resumes it.
    Resume,
    /// A first contact with an existing store (M6.3).
    Join,
    /// A first contact with no store and a legacy workspace.
    Genesis,
    /// A first contact with no store and no legacy workspace.
    Fresh,
}

/// The mode the ledger alone decides, `None` when the remote must say.
#[must_use]
pub const fn from_ledger(state: &LedgerState) -> Option<Mode> {
    match state.genesis {
        GenesisState::Running => Some(Mode::Resume),
        GenesisState::Done => Some(Mode::Ordinary),
        GenesisState::None if state.contacted => Some(Mode::Ordinary),
        GenesisState::None => None,
    }
}

/// The mode of a first contact from what the remote holds.
#[must_use]
pub const fn from_remote(format: bool, legacy_manifest: bool) -> Mode {
    match (format, legacy_manifest) {
        (true, _) => Mode::Join,
        (false, true) => Mode::Genesis,
        (false, false) => Mode::Fresh,
    }
}

/// Chooses the runner's mode, raises the legacy manifest, runs Brain's part.
///
/// True when the engine opens with legacy reuse: a genesis that kept an
/// original legacy manifest, or one that resumes.
///
/// # Errors
///
/// When the ledger or the remote cannot be read, or genesis cannot keep and
/// raise the legacy workspace manifest.
pub fn prepare(
    remote: &dyn Remote,
    state_dir: &Path,
    workspace: WorkspaceId,
    name: &str,
) -> Result<bool> {
    let state = ledger_state(state_dir)?;
    let mode = if let Some(mode) = from_ledger(&state) {
        mode
    } else {
        let format = remote
            .stat(brain_sync::layout::FORMAT)
            .context("looking for the sync store")?
            .is_some();
        let manifest = !format
            && remote
                .stat_legacy(WORKSPACE_MANIFEST)
                .context("looking for the legacy workspace manifest")?
                .is_some();
        from_remote(format, manifest)
    };
    log(format!("sync runner: {name} starts in mode {mode:?}"));
    let raise = match manifest::ensure_raised(remote, state_dir, workspace) {
        Ok(raise) => raise,
        // An established store syncs offline too: the next start raises it.
        Err(error) if matches!(mode, Mode::Ordinary | Mode::Resume) => {
            log(format!(
                "sync runner: {name}: the legacy workspace manifest could not be checked: {error:#}"
            ));
            Raise::Absent
        }
        Err(error) => return Err(error),
    };
    match mode {
        Mode::Genesis => genesis::prepare(remote, state_dir, workspace, &raise),
        Mode::Resume => {
            // A downgrade lowered it while the genesis was unfinished: the
            // legacy tree may have changed since it was listed.
            if raise == Raise::Raised {
                forget_listing(state_dir)?;
            }
            Ok(true)
        }
        Mode::Ordinary | Mode::Join | Mode::Fresh => Ok(false),
    }
}

#[cfg(test)]
mod tests;
