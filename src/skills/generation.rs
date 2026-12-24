//! Capture one reconciled instruction and extension generation before frontend work.
use super::{
    install_transaction::{InstallIdentity, package::ExtensionSnapshot},
    receipt::WorkspaceStamp,
    reconcile::{RefreshMode, acquire_for_launch, synchronize_locked},
};
use crate::workspace::WorkspaceContext;
use anyhow::{Context, Result, ensure};
use std::sync::{Mutex, PoisonError};

/// Serialize in-process launch workspace-generation checks so concurrent
/// `PendingLaunch` workers (for example restoring Main + Additional tabs) do
/// not race against each other on the legacy `sync.lock`, while an external
/// sync holding `sync.lock` still fails fast with `SyncBusy`.
static IN_PROCESS_LAUNCH_SYNC: Mutex<()> = Mutex::new(());

#[derive(Clone)]
pub(crate) struct PreparedWorkspaceGeneration {
    pub instructions: Vec<u8>,
    pub extensions: ExtensionSnapshot,
}

pub(crate) fn prepare_launch(workspace: &WorkspaceContext) -> Result<PreparedWorkspaceGeneration> {
    let _in_process = IN_PROCESS_LAUNCH_SYNC
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let identity = InstallIdentity::workspace(workspace)?;
    let _sync = identity.acquire_sync()?;
    let mut locked = acquire_for_launch(&identity)?;
    if identity.awaits_contact() {
        return unpublished(workspace, &locked);
    }
    synchronize_locked(
        &mut locked,
        &super::real_sources(workspace),
        &mut WorkspaceStamp::selected(workspace),
        RefreshMode::Compatibility,
        false,
    )?;
    let instructions = locked
        .read_package_file("AGENTS.md")?
        .context("missing published AGENTS.md")?;
    let metadata = locked
        .manifest()?
        .and_then(|manifest| manifest.package)
        .context("missing published workspace package")?;
    let extensions = metadata
        .extension_snapshot
        .context("published extension snapshot requires repair")?;
    let owned = metadata
        .instructions
        .context("missing published instruction ownership")?;
    let compiled = super::render::compile_catalog(&[], extensions.checked()?)?;
    ensure!(
        compiled.sources_sha256 == owned.receipt.sources_sha256
            && crate::workspace::instructions::verified_body(&instructions, &owned.receipt)?
                == compiled.workspace_body,
        "published instruction and extension generations differ"
    );
    Ok(PreparedWorkspaceGeneration {
        instructions,
        extensions,
    })
}

/// A launch while an empty root joining its sync waits for the remote's
/// files (C16): the package, whose `AGENTS.md` is portable, is not
/// published yet, so the instructions are composed in memory from what is
/// on disk and written nowhere.
fn unpublished(
    workspace: &WorkspaceContext,
    locked: &super::install_transaction::LockedInstall,
) -> Result<PreparedWorkspaceGeneration> {
    let compiled = super::install::compile_sources(&super::real_sources(workspace))?;
    let existing = locked.read_package_file("AGENTS.md")?;
    let prior = locked
        .manifest()?
        .and_then(|manifest| manifest.package)
        .and_then(|package| package.instructions)
        .map(|owned| owned.receipt);
    let package = compiled.compose_package(existing.as_deref(), prior.as_ref())?;
    Ok(PreparedWorkspaceGeneration {
        instructions: package.instructions.context("composed instructions")?.after,
        extensions: package
            .extension_snapshot
            .context("composed extension snapshot")?,
    })
}

pub(crate) fn render_capabilities(
    generation: &PreparedWorkspaceGeneration,
    workspace: &WorkspaceContext,
    actor: &crate::actor::ActorContext,
    plan: &crate::access::CapabilityPlan,
) -> Result<super::WorkspaceCapabilityReport> {
    let _in_process = IN_PROCESS_LAUNCH_SYNC
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let identity = InstallIdentity::workspace(workspace)?;
    let _sync = identity.acquire_sync()?;
    let locked = acquire_for_launch(&identity)?;
    super::install::render_workspace_capabilities(
        &locked,
        actor.user_id(),
        &generation.extensions,
        plan,
    )
}
