//! Journaled phase execution for a workspace migration.

use super::{
    CommandContext, Config, LegacySemanticSync, MigrationJournal, Path, PreparedMigration,
    PreparedUsers, Result, Step, TaskSchemaMigration, Terminal, backup_portable_data,
    migrate_inactive_owned, prepare_migration, verify,
};

pub(super) fn execute(
    context: &CommandContext,
    sync_config: &crate::sync::config::SyncConfig,
    terminal: Option<&mut Terminal>,
    prepared: Option<PreparedMigration>,
    backup_base: &Path,
    journal: &mut MigrationJournal,
) -> Result<()> {
    if journal.remaining_steps().first() == Some(&Step::LegacySemanticSync) {
        let theme = crate::theme::Theme::active();
        match super::super::final_sync(sync_config) {
            super::super::FinalSync::Legacy => {
                eprintln!("{}", theme.info(step_message(Step::LegacySemanticSync)));
                crate::sync::command::run_legacy_migration_sync(context, sync_config)?;
            }
            super::super::FinalSync::Engine => {
                eprintln!(
                    "{}",
                    theme.info("Syncing the workspace through its sync runner first...")
                );
                crate::sync::v2::command::setup::sync_and_wait(&context.workspace)?;
            }
        }
        journal.record_completed(Step::LegacySemanticSync)?;
    }

    let PreparedMigration {
        owner,
        config,
        users: prepared_users,
    } = if let Some(prepared) = prepared {
        prepared
    } else {
        prepare_migration(context, terminal)?
    };
    let steps = journal.remaining_steps().to_vec();
    for step in steps {
        let theme = crate::theme::Theme::active();
        let step_started = std::time::Instant::now();
        crate::logging::log(format!("workspace migration: step {step:?} starting"));
        eprintln!("{}", theme.info(step_message(step)));
        let step_result = run_step(
            step,
            context,
            sync_config,
            &owner,
            &config,
            &prepared_users,
            backup_base,
            journal,
        );
        match step_result {
            Ok(()) => crate::logging::log(format!(
                "workspace migration: step {step:?} ok in {} ms",
                step_started.elapsed().as_millis()
            )),
            Err(error) => {
                crate::logging::log(format!(
                    "workspace migration: step {step:?} failed after {} ms: {error:#}",
                    step_started.elapsed().as_millis()
                ));
                return Err(error);
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_step(
    step: Step,
    context: &CommandContext,
    sync_config: &crate::sync::config::SyncConfig,
    owner: &crate::tasks::store_lock::TaskStoreOwner,
    config: &Config,
    prepared_users: &PreparedUsers,
    backup_base: &Path,
    journal: &mut MigrationJournal,
) -> Result<()> {
    match step {
        Step::LegacySemanticSync => unreachable!("legacy sync is handled before preflight"),
        Step::BackupPortableData => {
            backup_portable_data(context.workspace.root(), backup_base, journal.backup_dir())?;
            journal.record_completed(step)?;
        }
        Step::EnsureWorkspaceManifest => {
            verify::manifest(context)?;
            journal.record_completed(step)?;
        }
        Step::EnsureUsersRegistry => {
            prepared_users.persist(context)?;
            journal.record_completed(step)?;
        }
        Step::MigrateTaskColumnsAndUuids => {
            migrate_inactive_owned(
                &context.workspace,
                owner,
                TaskSchemaMigration {
                    workspace_id: context.workspace.id(),
                    workspace_root: context.workspace.root(),
                    task_store_lock: &context.workspace.paths().task_store_lock(),
                    preexisting_backup_base: backup_base,
                    backup_dir: journal.backup_dir(),
                    legacy_semantic_sync: if sync_config.is_configured() {
                        LegacySemanticSync::Complete
                    } else {
                        LegacySemanticSync::NotConfigured
                    },
                    assignment_rewrites: prepared_users.assignment_rewrites(),
                },
            )?;
            journal.record_completed(step)?;
        }
        Step::PublishTaskSchemaTransition => {
            super::super::schema_transition::publish_task_schema_transition_owned(
                context,
                sync_config,
                owner,
            )?;
            journal.record_completed(step)?;
        }
        Step::ReconcileManagedTriage => {
            crate::tasks::triage_habits::apply_triage_habits_config_owned(
                &context.workspace,
                config.enable_triage_habits,
                owner,
            )?;
            journal.record_completed(step)?;
        }
        Step::RebuildDerivedData => {
            crate::reindex::run_owned(&context.workspace, true, true, true, owner)?;
            journal.record_completed(step)?;
        }
        Step::Verify => {
            let repaired = crate::tasks::schema::repair_current_duplicate_uuids(
                context.workspace.root(),
                context.workspace.id(),
            )?;
            if repaired {
                eprintln!(
                    "{}",
                    crate::theme::Theme::active()
                        .info("Repairing duplicate task UUIDs from an earlier writer...")
                );
                crate::reindex::run_owned(&context.workspace, true, true, true, owner)?;
            }
            if sync_config.is_configured() {
                super::super::schema_transition::publish_task_schema_transition_owned(
                    context,
                    sync_config,
                    owner,
                )?;
            }
            verify::completed(context, sync_config)?;
            journal.record_completed(step)?;
        }
        Step::MarkComplete => journal.mark_complete()?,
    }
    Ok(())
}

fn step_message(step: Step) -> &'static str {
    match step {
        Step::LegacySemanticSync => "Running the final legacy semantic sync...",
        Step::BackupPortableData => "Creating the durable portable-data backup...",
        Step::EnsureWorkspaceManifest => "Verifying the portable workspace identity...",
        Step::EnsureUsersRegistry => "Writing the portable user registry...",
        Step::MigrateTaskColumnsAndUuids => "Migrating task columns and UUID identity...",
        Step::PublishTaskSchemaTransition => {
            "Publishing task CSVs, baselines, and schema metadata..."
        }
        Step::ReconcileManagedTriage => "Reconciling managed triage habits...",
        Step::RebuildDerivedData => "Rebuilding derived indexes...",
        Step::Verify => "Verifying the completed workspace migration...",
        Step::MarkComplete => "Removing the completed migration journal...",
    }
}
