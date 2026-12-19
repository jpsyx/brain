//! Binds every sync-configured workspace to the new sync engine (plan unit
//! M6.1, design 5).
//!
//! `up` is offline and cheap, and runs on every invocation: each complete
//! legacy `sync` block gains `protocol` 2 and `v2_path`, and every complete
//! block gains the store's exclude (C21). The heavy work, genesis or join, is
//! ordinary runner work afterwards. `down` stops each bound workspace's
//! runner, puts back the minimum Brain version of the legacy workspace
//! manifest saved at the last raise (in the store, or else in the state
//! directory), and only into a manifest that requires exactly the sync
//! engine's Brain, records the store's path, and removes the binding; the
//! store's exclude and the local engine state are kept, and the next `up`
//! binds the same store again. Each workspace
//! returns on its own: one that cannot stays bound and the others go on
//! (M6 review). The installer stops every runner before it takes its
//! exclusive guard (C9), because a runner holds the shared invocation lock
//! like any Brain process.

mod restore;
mod store_path;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;

use crate::sync::config::SyncConfig;
use crate::sync::v2::{binding, client};
use crate::theme::Theme;
use crate::workspace::{
    MachineRegistry, RegistryError, RegistryStore, WorkspaceId, WorkspaceName, WorkspacePaths,
};

/// How long a runner gets to stop.
const STOP_LIMIT: Duration = Duration::from_secs(30);

pub(super) fn up(home: &Path) -> Result<()> {
    let store = super::active_registry_store(home);
    // Read without the lock first: every invocation runs this, and a bound
    // machine has nothing to write.
    let Some(mut preview) = registry(&store) else {
        crate::logging::log("startup migration: sync engine binding skipped; no readable registry");
        return Ok(());
    };
    if !bind_all(home, &mut preview) {
        return Ok(());
    }
    crate::logging::log("startup migration: binding workspaces to the new sync engine");
    store
        .transaction(|transaction| -> Result<()> {
            let Some((mut latest, on_disk_schema)) = load_for_sync_mutation(store.path()) else {
                crate::logging::log(
                    "startup migration: reloading the registry to bind failed; binding on a later invocation",
                );
                return Ok(());
            };
            if bind_all(home, &mut latest) {
                if on_disk_schema == crate::workspace::REGISTRY_SCHEMA_VERSION {
                    transaction.save(&latest)?;
                } else {
                    write_preserving_schema(store.path(), &latest, on_disk_schema)?;
                }
                crate::logging::log("startup migration: bound the workspaces to the new sync engine");
            }
            Ok(())
        })
        .context("bind the workspaces to the new sync engine")
}

pub(super) fn down(home: &Path) -> Result<()> {
    let store = super::active_registry_store(home);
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
    let mut returned: Vec<&str> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for workspace in &bound {
        let name = workspace.name.as_str();
        match return_one(&store, theme, workspace) {
            Ok(()) => {
                crate::logging::log(format!(
                    "startup migration: {name} returned to the legacy sync engine"
                ));
                eprintln!(
                    "{}",
                    theme.success(&format!("✓ {name} is back on the legacy sync engine."))
                );
                returned.push(name);
            }
            Err(error) => {
                crate::logging::log(format!(
                    "startup migration: returning {name} to the legacy sync engine failed: {error:#}"
                ));
                failed.push(format!("{error:#}\n{name} stays on the new sync engine."));
            }
        }
    }
    if failed.is_empty() {
        return Ok(());
    }
    let already = if returned.is_empty() {
        "none".to_owned()
    } else {
        returned.join(", ")
    };
    Err(anyhow!(
        "{}\nFix this and run the downgrade again; already returned: {already}.",
        failed.join("\n")
    ))
}

/// Returns one workspace to the legacy engine: its remote is read before
/// anything of it is written, then its manifest goes back, its store's
/// path is recorded, and its binding is removed. A failure leaves it bound.
fn return_one(store: &RegistryStore, theme: Theme, workspace: &Bound) -> Result<()> {
    let name = workspace.name.as_str();
    match plan(theme, workspace)? {
        restore::Restore::Nothing => {}
        restore::Restore::NewEngineOnly => eprintln!(
            "{}",
            theme.warning(&format!(
                "{name} was set up by the new sync engine and never synced by the legacy one: its remote stays as it is, and an older Brain cannot sync it."
            ))
        ),
        restore::Restore::Write(write) => {
            eprintln!(
                "{}",
                theme.info(&format!(
                    "Restoring the remote workspace manifest of {name}…"
                ))
            );
            if write.merged() {
                eprintln!(
                    "{}",
                    theme.info(&format!(
                        "Keeping the other changes to the remote workspace manifest of {name} since the upgrade; only its minimum Brain version goes back."
                    ))
                );
            }
            restore::apply(&workspace.name, &write)?;
        }
    }
    if let Some(path) = &workspace.store {
        store_path::remember(&workspace.state, path)?;
    }
    unbind(store, &workspace.name)
}

/// What `workspace`'s remote manifest needs. A bound block that cannot reach
/// its remote is refused: genesis may have raised that manifest.
fn plan(theme: Theme, workspace: &Bound) -> Result<restore::Restore> {
    let name = workspace.name.as_str();
    let Some(sync) = &workspace.sync else {
        bail!(
            "{name}: the downgrade must restore the remote workspace manifest, and this workspace's sync block lacks the bucket or the credentials to reach it. Put `b2_bucket`, `b2_key_id` and `b2_app_key` back in it, or, if this workspace never synced, remove `protocol` from it by hand"
        );
    };
    eprintln!(
        "{}",
        theme.info(&format!(
            "Reading the saved workspace manifest of {name} from its sync store…"
        ))
    );
    restore::plan(&workspace.name, workspace.id, &workspace.state, sync)
}

/// Removes `name`'s binding in its own registry transaction.
fn unbind(store: &RegistryStore, name: &WorkspaceName) -> Result<()> {
    store
        .transaction(|transaction| -> Result<()> {
            let (mut latest, on_disk_schema) = load_for_sync_mutation_strict(store.path())?;
            if let Some(block) = latest
                .workspaces
                .get_mut(name)
                .and_then(|record| record.env.get_mut("sync"))
                && binding::unbind(block)
            {
                if on_disk_schema == crate::workspace::REGISTRY_SCHEMA_VERSION {
                    transaction.save(&latest)?;
                } else {
                    write_preserving_schema(store.path(), &latest, on_disk_schema)?;
                }
            }
            Ok(())
        })
        .with_context(|| format!("return {} to the legacy sync engine", name.as_str()))
}

/// Stops the runner of every registered workspace that has engine state,
/// for the installer before its exclusive guard (C9).
pub(super) fn stop_runners(home: &Path) -> Result<()> {
    let Some(registry) = registry(&super::active_registry_store(home)) else {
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
    let stopped = client::stop_all_at(state, STOP_LIMIT);
    match &stopped {
        Ok(()) => crate::logging::log(format!(
            "startup migration: stopped the sync runner of {}",
            name.as_str()
        )),
        Err(error) => crate::logging::log(format!(
            "startup migration: stopping the sync runner of {} failed: {error:#}",
            name.as_str()
        )),
    }
    stopped
}

/// The machine registry, or `None` when it is absent or unreadable. Startup
/// migrations run before registry bootstrap and may straddle schema transitions
/// (such as v4 <-> v5 during `0.122.0` upgrades/downgrades), so readable older
/// schemas are accepted while future or damaged registries are skipped.
fn registry(store: &RegistryStore) -> Option<MachineRegistry> {
    match RegistryStore::load_readable(store.path()) {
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

fn load_for_sync_mutation(path: &Path) -> Option<(MachineRegistry, u32)> {
    load_for_sync_mutation_strict(path).ok()
}

fn load_for_sync_mutation_strict(path: &Path) -> Result<(MachineRegistry, u32)> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("inspect {}", path.display()))?;
    anyhow::ensure!(
        meta.file_type().is_file(),
        "refusing unsafe non-regular registry {}",
        path.display()
    );
    let raw_bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let raw_doc: Value = serde_json::from_slice(&raw_bytes)
        .with_context(|| format!("parse {}", path.display()))?;
    let on_disk_schema = raw_doc
        .get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|version| u32::try_from(version).ok())
        .ok_or_else(|| anyhow!("missing or invalid registry schema_version"))?;
    anyhow::ensure!(
        (2..=crate::workspace::REGISTRY_SCHEMA_VERSION).contains(&on_disk_schema),
        "unsupported registry schema_version {on_disk_schema}"
    );
    let registry = RegistryStore::load_readable(path)?;
    Ok((registry, on_disk_schema))
}

fn write_preserving_schema(
    path: &Path,
    registry: &MachineRegistry,
    on_disk_schema: u32,
) -> Result<()> {
    // Preserve raw on-disk structure (including non-hoisted v2/v3 layout) and
    // update only `workspaces.<name>.env.sync` so we never write a hoisted v5
    // top-level `env` map under an older schema tag.
    let raw_bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let mut doc: Value = serde_json::from_slice(&raw_bytes)
        .with_context(|| format!("parse {}", path.display()))?;
    if let Some(object) = doc.as_object_mut() {
        object.insert("schema_version".to_owned(), Value::from(on_disk_schema));
        if let Some(ws_map) = object.get_mut("workspaces").and_then(Value::as_object_mut) {
            for (name, record) in &registry.workspaces {
                if let Some(entry) = ws_map.get_mut(name.as_str()).and_then(Value::as_object_mut) {
                    let env_obj = entry
                        .entry("env".to_owned())
                        .or_insert_with(|| Value::Object(serde_json::Map::new()));
                    if let Some(env_map) = env_obj.as_object_mut() {
                        match record.env.get("sync") {
                            Some(sync_val) => {
                                env_map.insert("sync".to_owned(), sync_val.clone());
                            }
                            None => {
                                env_map.remove("sync");
                            }
                        }
                    }
                }
            }
        }
    }
    RegistryStore::save_raw_value_atomic(path, &doc)
        .with_context(|| format!("persist registry {}", path.display()))
}

/// Applies [`binding::bind_ready`] to every record, with the store a
/// downgrade recorded for it. Returns whether any changed.
fn bind_all(home: &Path, registry: &mut MachineRegistry) -> bool {
    let mut changed = false;
    for record in registry.workspaces.values_mut() {
        if let Some(block) = record.env.get_mut("sync") {
            let state = WorkspacePaths::new(home, record.workspace_id).sync_v2_dir();
            changed |= binding::bind_ready(block, store_path::recall(&state).as_deref());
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
    /// The store it is bound to.
    store: Option<String>,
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
                store: binding::bound_store(block),
            })
        })
        .collect()
}

/// The block's remote settings when it names a bucket and its credentials,
/// whether sync is enabled or not: a workspace switched off after genesis
/// still has a raised manifest to put back.
fn reachable(block: &Value) -> Option<SyncConfig> {
    let sync = match serde_json::from_value::<SyncConfig>(block.clone()) {
        Ok(sync) => sync,
        Err(error) => {
            crate::logging::log(format!(
                "startup migration: a bound workspace's sync block does not parse: {error}; treating it as unreachable"
            ));
            return None;
        }
    };
    [&sync.b2_bucket, &sync.b2_key_id, &sync.b2_app_key]
        .iter()
        .all(|value| !value.trim().is_empty())
        .then_some(sync)
}
