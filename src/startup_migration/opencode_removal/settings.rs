//! The env values that named OpenCode in the machine registry.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde_json::{Map, Value, json};

use crate::agent::default_frontend::ENV_VAR as DEFAULT_FRONTEND_VAR;
use crate::agent::retired::{OPENCODE_COMMAND_VAR, is_opencode_name};
use crate::startup_migration::session_grant::read_confined_regular_bytes;
use crate::startup_migration::{active_registry_store, machine_config_dir_for};
use crate::theme::Theme;
use crate::workspace::RegistryStore;

const MAX_BYTES: usize = 4 * 1024 * 1024;

/// One workspace whose env named OpenCode.
#[derive(Debug, PartialEq)]
pub(super) struct ClearedWorkspace {
    name: String,
    id: String,
    values: Map<String, Value>,
}

impl ClearedWorkspace {
    /// What changed for this workspace, without printing its private command.
    pub(super) fn notice(&self, theme: Theme) -> String {
        if self.values.contains_key(DEFAULT_FRONTEND_VAR) {
            return format!(
                "{} {} {}",
                theme.warning(&format!(
                    "Brain no longer runs OpenCode, so {} now launches Claude.",
                    self.name
                )),
                theme.muted("Choose another frontend with"),
                theme.accent(&format!(
                    "brain env set {DEFAULT_FRONTEND_VAR}=codex -b {}",
                    self.name
                )),
            );
        }
        theme.info(&format!(
            "Brain no longer runs OpenCode, so it removed the unused {OPENCODE_COMMAND_VAR} value of {}.",
            self.name
        ))
    }
}

/// Clear every workspace env value that names OpenCode, saving each one first.
pub(super) fn clear(home: &Path) -> Result<Vec<ClearedWorkspace>> {
    let store = active_registry_store(home);
    if !store.path().exists() || take_opencode_values(&mut read(store.path())?).is_empty() {
        return Ok(Vec::new());
    }
    store.transaction(|_| {
        let mut registry = read(store.path())?;
        let cleared = take_opencode_values(&mut registry);
        if !cleared.is_empty() {
            let backup = backup_path(home);
            let mut saved = read_backup(&backup)?;
            for workspace in &cleared {
                let entry = saved
                    .entry(workspace.id.clone())
                    .or_insert_with(|| json!({}));
                if let Some(entry) = entry.as_object_mut() {
                    entry.extend(workspace.values.clone());
                }
            }
            RegistryStore::save_raw_value_atomic(&backup, &json!({"workspaces": saved}))
                .with_context(|| format!("save OpenCode settings to {}", backup.display()))?;
            RegistryStore::save_raw_value_atomic(store.path(), &registry).with_context(|| {
                format!("clear OpenCode settings in {}", store.path().display())
            })?;
        }
        Ok(cleared)
    })
}

/// Return the saved values a workspace has not replaced since, then drop the
/// backup.
pub(super) fn restore(home: &Path) -> Result<()> {
    let backup = backup_path(home);
    let store = active_registry_store(home);
    if !backup.exists() || !store.path().exists() {
        return Ok(());
    }
    store.transaction(|_| -> Result<()> {
        let saved = read_backup(&backup)?;
        let mut registry = read(store.path())?;
        put_back(&mut registry, &saved);
        RegistryStore::save_raw_value_atomic(store.path(), &registry)
            .with_context(|| format!("restore OpenCode settings in {}", store.path().display()))?;
        std::fs::remove_file(&backup)
            .with_context(|| format!("remove restored settings {}", backup.display()))
    })
}

/// Remove and return the OpenCode values of every workspace in `registry`.
fn take_opencode_values(registry: &mut Value) -> Vec<ClearedWorkspace> {
    let Some(workspaces) = registry
        .get_mut("workspaces")
        .and_then(Value::as_object_mut)
    else {
        return Vec::new();
    };
    workspaces
        .iter_mut()
        .filter_map(|(name, record)| {
            let id = record.get("workspace_id")?.as_str()?.to_owned();
            let env = record.get_mut("env")?.as_object_mut()?;
            let mut values = Map::new();
            if let Some(command) = env.remove(OPENCODE_COMMAND_VAR) {
                values.insert(OPENCODE_COMMAND_VAR.to_owned(), command);
            }
            if env
                .get(DEFAULT_FRONTEND_VAR)
                .and_then(Value::as_str)
                .is_some_and(is_opencode_name)
                && let Some(frontend) = env.remove(DEFAULT_FRONTEND_VAR)
            {
                values.insert(DEFAULT_FRONTEND_VAR.to_owned(), frontend);
            }
            (!values.is_empty()).then(|| ClearedWorkspace {
                name: name.clone(),
                id,
                values,
            })
        })
        .collect()
}

fn put_back(registry: &mut Value, saved: &Map<String, Value>) {
    let Some(workspaces) = registry
        .get_mut("workspaces")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    for record in workspaces.values_mut() {
        let Some(values) = record
            .get("workspace_id")
            .and_then(Value::as_str)
            .and_then(|id| saved.get(id))
            .and_then(Value::as_object)
        else {
            continue;
        };
        let Some(record) = record.as_object_mut() else {
            continue;
        };
        if let Some(env) = record
            .entry("env")
            .or_insert_with(|| json!({}))
            .as_object_mut()
        {
            for (name, value) in values {
                env.entry(name.clone()).or_insert_with(|| value.clone());
            }
        }
    }
}

fn read(path: &Path) -> Result<Value> {
    serde_json::from_slice(&read_confined_regular_bytes(path, MAX_BYTES)?)
        .with_context(|| format!("parse registry {}", path.display()))
}

fn backup_path(home: &Path) -> PathBuf {
    machine_config_dir_for(home).join("migrations/opencode-frontend.json")
}

/// The saved values by workspace UUID, empty when nothing was saved yet.
fn read_backup(path: &Path) -> Result<Map<String, Value>> {
    if !path.exists() {
        return Ok(Map::new());
    }
    let document: Value = serde_json::from_slice(&read_confined_regular_bytes(path, MAX_BYTES)?)
        .with_context(|| {
            format!(
                "read saved OpenCode settings {}; delete that file to continue without them",
                path.display()
            )
        })?;
    Ok(document
        .get("workspaces")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAMILY: &str = "11111111-1111-4111-8111-111111111111";

    fn registry(env: &Value) -> Value {
        json!({
            "schema_version": 5,
            "unknown_field": true,
            "workspaces": {"family": {"workspace_id": FAMILY, "env": env}}
        })
    }

    #[test]
    fn only_values_that_name_opencode_are_taken() {
        let mut document = registry(&json!({
            "default_agent_frontend": "OpenCode",
            "opencode_cmd": "opencode --model x",
            "codex_cmd": "codex"
        }));

        let cleared = take_opencode_values(&mut document);

        assert_eq!(document, registry(&json!({"codex_cmd": "codex"})));
        assert_eq!(cleared.len(), 1);
        assert_eq!(cleared[0].id, FAMILY);
        assert_eq!(cleared[0].values.len(), 2);
        assert!(take_opencode_values(&mut document).is_empty());
    }

    #[test]
    fn a_value_set_since_the_upgrade_is_never_replaced() {
        let mut document = registry(&json!({"default_agent_frontend": "pi"}));
        let saved = json!({
            FAMILY: {"default_agent_frontend": "opencode", "opencode_cmd": "saved"},
            "22222222-2222-4222-8222-222222222222": {"opencode_cmd": "unregistered"}
        });

        put_back(&mut document, saved.as_object().unwrap());

        assert_eq!(
            document,
            registry(&json!({"default_agent_frontend": "pi", "opencode_cmd": "saved"}))
        );
    }

    #[test]
    fn the_notice_says_what_launches_now_and_never_prints_the_command() {
        let mut document = registry(&json!({"opencode_cmd": "opencode --key secret"}));
        let unused = take_opencode_values(&mut document)[0].notice(Theme::dark(false));
        assert!(unused.contains("opencode_cmd"), "{unused}");
        assert!(!unused.contains("secret"), "{unused}");
        assert!(!unused.contains("Claude"), "{unused}");

        let mut document = registry(&json!({"default_agent_frontend": "opencode"}));
        let chosen = take_opencode_values(&mut document)[0].notice(Theme::dark(false));
        assert!(chosen.contains("family now launches Claude"), "{chosen}");
        assert!(
            chosen.contains("brain env set default_agent_frontend=codex -b family"),
            "{chosen}"
        );
    }
}
