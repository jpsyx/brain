//! Binds every sync-configured workspace to the new sync engine (plan unit
//! M6.1, design 5).
//!
//! `up` is offline and cheap, and runs on every invocation: each complete
//! legacy `sync` block gains `protocol` 2 and `v2_path`, and every complete
//! block gains the store's exclude (C21). The heavy work, genesis or join, is
//! ordinary runner work afterwards. `down` stops each bound workspace's
//! runner, puts back the legacy workspace manifest genesis saved in the
//! store, and removes the binding; the store's exclude and the local engine
//! state are kept. The installer stops every runner before it takes its
//! exclusive guard (C9), because a runner holds the shared invocation lock
//! like any Brain process.

mod restore;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result};
use serde_json::Value;

use crate::sync::config::{SyncConfig, SyncConfigInspection};
use crate::sync::v2::{binding, client};
use crate::theme::Theme;
use crate::workspace::{
    MachineRegistry, RegistryError, RegistryStore, WorkspaceId, WorkspaceName, WorkspacePaths,
};

/// How long a runner gets to stop.
const STOP_LIMIT: Duration = Duration::from_secs(30);

pub(super) fn up(_home: &Path) -> Result<()> {
    let store = RegistryStore::real();
    // Read without the lock first: every invocation runs this, and a bound
    // machine has nothing to write.
    let Some(mut preview) = registry(&store) else {
        return Ok(());
    };
    if !bind_all(&mut preview) {
        return Ok(());
    }
    store
        .transaction(|transaction| -> Result<()> {
            let Ok(mut latest) = transaction.load() else {
                return Ok(());
            };
            if bind_all(&mut latest) {
                transaction.save(&latest)?;
            }
            Ok(())
        })
        .context("bind the workspaces to the new sync engine")
}

pub(super) fn down(home: &Path) -> Result<()> {
    let store = RegistryStore::real();
    let Some(registry) = registry(&store) else {
        return Ok(());
    };
    let bound = bound_workspaces(home, &registry);
    if bound.is_empty() {
        return Ok(());
    }
    let theme = Theme::active();
    for workspace in &bound {
        stop_runner(theme, &workspace.name, &workspace.state)?;
    }
    // Every remote read before any write, and every remote write before the
    // registry changes: an unreachable remote changes nothing anywhere.
    let mut writes = Vec::new();
    for workspace in &bound {
        if let Some(sync) = &workspace.sync {
            eprintln!(
                "{}",
                theme.info(&format!(
                    "Reading the saved workspace manifest of {} from its sync store…",
                    workspace.name.as_str()
                ))
            );
            if let Some(write) = restore::plan(&workspace.name, workspace.id, sync)? {
                writes.push((&workspace.name, write));
            }
        }
    }
    for (name, write) in &writes {
        eprintln!(
            "{}",
            theme.info(&format!(
                "Restoring the remote workspace manifest of {}…",
                name.as_str()
            ))
        );
        restore::apply(name, write)?;
    }
    store
        .transaction(|transaction| -> Result<()> {
            let mut latest = transaction.load()?;
            for workspace in &bound {
                if let Some(block) = latest
                    .workspaces
                    .get_mut(&workspace.name)
                    .and_then(|record| record.env.get_mut("sync"))
                {
                    binding::unbind(block);
                }
            }
            transaction.save(&latest)?;
            Ok(())
        })
        .context("return the workspaces to the legacy sync engine")?;
    for workspace in &bound {
        eprintln!(
            "{}",
            theme.success(&format!(
                "✓ {} is back on the legacy sync engine.",
                workspace.name.as_str()
            ))
        );
    }
    Ok(())
}

/// Stops the runner of every registered workspace that has engine state,
/// for the installer before its exclusive guard (C9).
pub(super) fn stop_runners(home: &Path) -> Result<()> {
    let Some(registry) = registry(&RegistryStore::real()) else {
        return Ok(());
    };
    let theme = Theme::active();
    for (name, record) in &registry.workspaces {
        let state = WorkspacePaths::new(home, record.workspace_id).sync_v2_dir();
        if state.is_dir() {
            stop_runner(theme, name, &state)?;
        }
    }
    Ok(())
}

fn stop_runner(theme: Theme, name: &WorkspaceName, state: &Path) -> Result<()> {
    if !client::runner_alive_at(state)? {
        return Ok(());
    }
    eprintln!(
        "{}",
        theme.info(&format!("Stopping the sync runner of {}…", name.as_str()))
    );
    client::stop_all_at(state, STOP_LIMIT)
}

/// The machine registry, or `None` when it is absent or unreadable. Startup
/// migrations run before registry bootstrap, so an old schema or a damaged
/// file is the bootstrap's to report; `up` binds on a later invocation.
fn registry(store: &RegistryStore) -> Option<MachineRegistry> {
    match RegistryStore::load_from(store.path()) {
        Ok(registry) => Some(registry),
        Err(RegistryError::Io {
            kind: std::io::ErrorKind::NotFound,
            ..
        }) => None,
        Err(error) => {
            crate::logging::log(format!("sync engine migration: registry skipped: {error}"));
            None
        }
    }
}

/// Applies [`binding::bind_ready`] to every record. Returns whether any changed.
fn bind_all(registry: &mut MachineRegistry) -> bool {
    let mut changed = false;
    for record in registry.workspaces.values_mut() {
        if let Some(block) = record.env.get_mut("sync") {
            changed |= binding::bind_ready(block);
        }
    }
    changed
}

/// A workspace `down` returns to the legacy engine.
struct Bound {
    name: WorkspaceName,
    id: WorkspaceId,
    state: PathBuf,
    /// The block's settings when it is complete enough to reach the remote.
    sync: Option<SyncConfig>,
}

fn bound_workspaces(home: &Path, registry: &MachineRegistry) -> Vec<Bound> {
    registry
        .workspaces
        .iter()
        .filter_map(|(name, record)| {
            let block = record
                .env
                .get("sync")
                .filter(|block| binding::is_bound(block))?;
            Some(Bound {
                name: name.clone(),
                id: record.workspace_id,
                state: WorkspacePaths::new(home, record.workspace_id).sync_v2_dir(),
                sync: reachable(block),
            })
        })
        .collect()
}

fn reachable(block: &Value) -> Option<SyncConfig> {
    match SyncConfig::inspect_value(Some(block)) {
        SyncConfigInspection::Ready(sync) => Some(*sync),
        SyncConfigInspection::Off | SyncConfigInspection::Incomplete => None,
    }
}
