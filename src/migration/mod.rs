//! Journaled rollout from legacy task identity to multi-workspace identity.

use anyhow::{Context as _, Result, bail};

mod backup;
mod coordinator;
mod journal;
mod legacy_join;
mod mapping_prompt;
mod plan;
mod schema_transition;
mod steps;
mod users;
mod verify;

pub use backup::{backup_directory, backup_portable_data};
pub(crate) use coordinator::run;
pub use journal::{JournalRequest, MigrationJournal};
pub(crate) use legacy_join::join_legacy_to_current;
pub use legacy_join::join_legacy_to_current_with_transport;
pub use plan::{MigrationState, PlanInput, Step, discover_state, migration_plan};
pub use schema_transition::publish_task_schema_transition_with_transport;
pub use steps::{
    MappingIssue, MappingResolution, MigrationGate, MigrationGateInput, apply_mapping_resolution,
    headless_mapping_remediation, mapping_issues, migration_gate,
};

pub(crate) fn require_no_active_rollout(paths: &crate::workspace::WorkspacePaths) -> Result<()> {
    let journal = paths.migration_journal();
    match std::fs::metadata(&journal) {
        Ok(_) => bail!(
            "workspace migration is incomplete; resume `brain workspace migrate` before syncing"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| {
            format!(
                "checking active workspace migration journal {}",
                journal.display()
            )
        }),
    }
}

pub(crate) fn with_activation_lock<T>(
    paths: &crate::workspace::WorkspacePaths,
    activate: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let _guard = crate::sync::lock::try_acquire(&paths.sync_lock()).ok_or_else(|| {
        anyhow::anyhow!("another sync owns this workspace; retry migration after it finishes")
    })?;
    activate()
}

/// Runs `activate` with the workspace's sync held still: under the legacy
/// lock for a legacy workspace, or after stopping the runner for a
/// workspace on the new engine, which takes no sync lock (design 4.12).
pub(crate) fn activate_for<T>(
    context: &crate::workspace::CommandContext,
    activate: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let sync = crate::sync::config::SyncConfig::load(context);
    activate_with(
        context.workspace.paths(),
        crate::sync::v2::quiet::needs_quiet_for(&sync),
        || {
            crate::sync::v2::command::setup::stop_runner(
                &context.workspace,
                crate::theme::Theme::active(),
            )
        },
        activate,
    )
}

/// [`activate_for`] with the decision and the stop made by the caller.
pub(crate) fn activate_with<T>(
    paths: &crate::workspace::WorkspacePaths,
    needs_quiet: bool,
    stop: impl FnOnce() -> Result<()>,
    activate: impl FnOnce() -> Result<T>,
) -> Result<T> {
    if needs_quiet {
        return with_activation_lock(paths, activate);
    }
    stop()?;
    activate()
}

/// How the sync that runs before the migration's local steps is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FinalSync {
    /// The legacy semantic sync, under the activation lock.
    Legacy,
    /// One `Sync` request to the runner, followed until it is done.
    Engine,
}

pub(crate) fn final_sync(config: &crate::sync::config::SyncConfig) -> FinalSync {
    if crate::sync::v2::Protocol::of(config) == crate::sync::v2::Protocol::V2 {
        FinalSync::Engine
    } else {
        FinalSync::Legacy
    }
}

#[cfg(test)]
mod activation_tests;
