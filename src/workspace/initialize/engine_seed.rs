//! First-run seeding of an empty root bound to the new sync engine (M5
//! review, clarification C16).
//!
//! Seeding writes files a remote may already hold (`.config/config.json`,
//! the instruction templates, the lookup CSVs, the managed habit rows).
//! Written before the runner has seen the remote, each would be captured as
//! a local edit newer than the remote's version and win everywhere. So an
//! empty root records that its seed is owed, in the engine's state
//! directory, and a later command seeds it once the first discover cycle
//! has completed and nothing waits to install. Every seed write is
//! write-only-when-absent, so a file the remote supplied is never touched.
//!
//! The task store is not part of this: its two tables carry no cells when
//! only their headers are written, and its counters and schema document are
//! never synced (C4), so it is written before first contact and task
//! commands work on a joining Mac at once.

use std::path::PathBuf;

use anyhow::{Context, Result};
use brain_sync::client::{Phase, Status};
use brain_sync::ledger::PendingKind;

use super::WorkspaceContext;
use super::seed::seed_empty_workspace;

/// The mark that an empty root's seed is owed.
const OWED: &str = "workspace-seed.owed";

/// Whether an owed seed may be written now. Pure.
///
/// Only once a discover cycle has completed (C16), the runner is not
/// downloading or installing, and no install waits for a missing object: a
/// file the remote holds is then on disk, and the absent-only writes add
/// only what the remote lacks. An unreadable status waits.
#[must_use]
pub(crate) fn ready(status: Option<&Status>) -> bool {
    status.is_some_and(|status| {
        status.last_check_ms.is_some()
            && matches!(status.phase, Phase::Idle | Phase::Stopped)
            && !status.transfers.iter().any(|transfer| !transfer.upload)
            && !status
                .pending
                .iter()
                .any(|row| row.kind == PendingKind::MissingObject)
    })
}

fn owed_path(workspace: &WorkspaceContext) -> PathBuf {
    workspace.paths().sync_v2_dir().join(OWED)
}

/// True while the empty root whose engine state is in `state_dir` is owed
/// its seed: its remote files may still be on their way, so nothing Brain
/// writes on its own may land there yet.
#[must_use]
pub(crate) fn owed_at(state_dir: &std::path::Path) -> bool {
    state_dir.join(OWED).exists()
}

/// Records that `workspace`'s empty root is owed its seed.
pub(super) fn owe(workspace: &WorkspaceContext) -> Result<()> {
    let path = owed_path(workspace);
    let parent = path.parent().context("the sync state directory")?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("create the sync state directory {}", parent.display()))?;
    std::fs::write(&path, b"").with_context(|| format!("record {}", path.display()))?;
    crate::logging::log(format!(
        "workspace: {} is owed its seed until the engine settles ({})",
        workspace.name().as_str(),
        path.display()
    ));
    Ok(())
}

/// Seeds an owed root once [`ready`], then asks the runner to publish it.
/// Returns at once otherwise; a later command looks again.
pub(super) fn settle(
    workspace: &WorkspaceContext,
    command: Option<&crate::workspace::CommandContext>,
) -> Result<()> {
    let owed = owed_path(workspace);
    if !owed.exists() {
        return Ok(());
    }
    let theme = crate::theme::Theme::active();
    let status = crate::sync::v2::client::status(workspace).inspect_err(|error| {
        crate::logging::log(format!(
            "workspace: reading the sync status of {} for seeding failed: {error:#}",
            workspace.name().as_str()
        ));
    });
    if !ready(status.ok().as_ref()) {
        crate::logging::log(format!(
            "workspace: {} still owes its seed; the engine has not settled",
            workspace.name().as_str()
        ));
        eprintln!(
            "{}",
            theme.info(&format!(
                "Joining {} from its sync; its files arrive in the background, and anything the remote lacks is set up once they have.",
                workspace.name().as_str()
            ))
        );
        return Ok(());
    }
    crate::logging::log(format!(
        "workspace: seeding the owed empty workspace {}",
        workspace.name().as_str()
    ));
    seed_empty_workspace(workspace)?;
    std::fs::remove_file(&owed).with_context(|| format!("remove {}", owed.display()))?;
    eprintln!("{}", theme.success("Initialized the empty workspace"));
    if let Some(command) = command {
        crate::command::sync::run_startup_sync(command, crate::sync::args::Direction::Push)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
