//! A pending receive permits only its explicit pull or repair continuation before publication.
use crate::{
    cli::{Cli, Cmd, SyncAction},
    sync::{
        args::Direction,
        journal::{Journal, ReceivePhase},
        verify::Outcome,
    },
    workspace::{BootstrapContext, WorkspacePaths, WorkspaceRecord},
};
use anyhow::{Result, ensure};

pub(super) fn recover_pull(cli: &mut Cli) -> Result<bool> {
    let Some(Cmd::Sync(args)) = &cli.command else {
        return Ok(false);
    };
    let direction = match (&args.action, args.pull, args.push) {
        (None, true, false) => Direction::Pull,
        (Some(SyncAction::Repair | SyncAction::Init), false, false) => Direction::Resync,
        _ => return Ok(false),
    };
    let Some(record) = crate::workspace::recovery_record(cli)? else {
        return Ok(false);
    };
    let home = super::home_dir()?;
    let paths = WorkspacePaths::new(&home, record.workspace_id);
    if !interrupted(&record, &paths)? {
        return Ok(false);
    }
    crate::logging::log(format!(
        "startup migration: recovering an interrupted receive for workspace {}",
        record.workspace_id
    ));
    super::run_current_with_setup(|| {
        let BootstrapContext::Ready(command) = crate::workspace::bootstrap(cli)? else {
            anyhow::bail!("interrupted receive recovery requires a ready registered workspace");
        };
        ensure!(
            command.workspace.id() == record.workspace_id,
            "receive workspace identity changed during startup"
        );
        let _sync = crate::sync::lock::try_acquire(&paths.sync_lock()).ok_or_else(|| {
            anyhow::anyhow!(
                "workspace sync is busy; retry the requested pull or repair when it completes"
            )
        })?;
        ensure!(
            Journal::receive_phase(&paths.sync_journal(), &record.workspace_id.to_string())?
                == Some(ReceivePhase::Receiving),
            "receive state changed before recovery"
        );
        crate::migration::require_no_active_rollout(&paths)?;
        crate::tasks::schema::ensure_schema_document(command.workspace.root())?;
        transfer(
            &command.workspace,
            &crate::sync::config::SyncConfig::load(&command),
            direction,
            false,
        )
    })?;
    eprintln!(
        "{}",
        crate::theme::Theme::active()
            .success("Workspace receive and package reconciliation complete.")
    );
    Ok(true)
}

/// Whether `record`'s legacy journal holds an interrupted receive. A
/// workspace whose sync never needs quiet has none, and neither its lock nor
/// its journal is read.
fn interrupted(record: &WorkspaceRecord, paths: &WorkspacePaths) -> Result<bool> {
    if !crate::sync::v2::quiet::needs_quiet_record(record) {
        return Ok(false);
    }
    Ok(
        Journal::receive_phase(&paths.sync_journal(), &record.workspace_id.to_string())?
            == Some(ReceivePhase::Receiving),
    )
}

/// Continue a receive under the caller's validated UUID sync ownership.
pub(super) fn transfer(
    workspace: &crate::workspace::WorkspaceContext,
    config: &crate::sync::config::SyncConfig,
    direction: Direction,
    installer: bool,
) -> Result<()> {
    let now = chrono::Utc::now();
    let timestamp = now.to_rfc3339();
    let date = now.format("%Y-%m-%d").to_string();
    eprintln!(
        "{}",
        crate::theme::Theme::active().info("Completing the interrupted workspace receive…")
    );
    let outcome = if installer {
        crate::sync::command::recover_installer_receive(
            workspace,
            config,
            (&timestamp, &timestamp, &date),
        )?
    } else {
        crate::sync::command::sync_once(
            workspace,
            config,
            direction,
            (&timestamp, &timestamp, &date),
        )?
    };
    match outcome {
        Outcome::Clean => {
            crate::logging::log(format!(
                "startup migration: the interrupted receive of {} completed cleanly",
                workspace.name().as_str()
            ));
            if direction == Direction::Resync {
                crate::command::sync::reconcile_after_successful_repair(workspace, true)?;
            }
            Ok(())
        }
        Outcome::NeedsAttention(message) | Outcome::Aborted(message) => {
            crate::logging::log(format!(
                "startup migration: receive recovery for {} did not complete cleanly: {message}",
                workspace.name().as_str()
            ));
            anyhow::bail!("receive recovery did not complete cleanly: {message}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::WorkspaceId;

    fn record(sync: serde_json::Value) -> WorkspaceRecord {
        let mut env = serde_json::Map::new();
        env.insert("sync".to_owned(), sync);
        WorkspaceRecord {
            workspace_id: WorkspaceId::new(),
            root: std::path::PathBuf::from("/nowhere"),
            aliases: std::collections::BTreeSet::new(),
            local_user_id: "member".to_owned(),
            receiver_enabled: false,
            env,
        }
    }

    /// Plan unit M5.6: with the legacy lock held and a `receiving` row in
    /// the legacy journal, a workspace on protocol 2 has nothing to recover.
    #[test]
    fn recover_pull_does_nothing_for_v2() {
        let home = tempfile::tempdir().unwrap();
        let v2 = record(serde_json::json!({"enabled": true, "protocol": 2}));
        let paths = WorkspacePaths::new(home.path(), v2.workspace_id);
        let _legacy = crate::sync::v2::quiet::testing::hold_legacy_sync_at(&paths, v2.workspace_id);
        assert!(!interrupted(&v2, &paths).unwrap());

        let legacy = record(serde_json::json!({"enabled": true}));
        let paths = WorkspacePaths::new(home.path(), legacy.workspace_id);
        let _held =
            crate::sync::v2::quiet::testing::hold_legacy_sync_at(&paths, legacy.workspace_id);
        assert!(interrupted(&legacy, &paths).unwrap(), "legacy is unchanged");
    }
}
