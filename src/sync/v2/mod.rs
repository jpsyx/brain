//! Brain's side of the v2 sync engine (`crates/brain-sync`).
//!
//! Plan `docs/superpowers/plans/2026-11-18-sync-engine.md`. The engine knows
//! files and cells; this module teaches it Brain's own stores, and it is the
//! only Brain code that talks to the engine.
//!
//! [`Protocol`] routes each surface: a workspace whose `sync` block says
//! `"protocol": 2` syncs through this module, every other one through the
//! legacy engine. [`engine_active`] adds `enabled`: a switched-off protocol
//! 2 block starts no runner.

pub mod binding;
pub mod client;
pub mod command;
pub mod config;
pub mod contact;
pub mod frontend;
pub mod hooks;
pub mod lease;
pub mod migrate;
pub mod quiet;
pub mod remote;
pub mod runner;
pub mod status;
pub mod table;
pub mod watch;

use crate::sync::config::SyncConfig;
use crate::workspace::{RegistryStore, WorkspaceContext};

/// The sink every v2 engine, runner, daemon, and lease in this process
/// records through: Brain's run log. A no-op until a logger is installed,
/// so read-only status probes stay side-effect free.
#[must_use]
pub fn log_sink() -> brain_sync::log::LogSink {
    std::sync::Arc::new(|line| crate::logging::log(line))
}

/// Which engine syncs a workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    /// `rclone bisync` (`src/sync/`).
    Legacy,
    /// The v2 engine (this module).
    V2,
}

impl Protocol {
    /// `V2` exactly when the block says `"protocol": 2`.
    #[must_use]
    pub fn of(config: &SyncConfig) -> Self {
        if config.protocol == Some(brain_sync::PROTOCOL) {
            Self::V2
        } else {
            Self::Legacy
        }
    }
}

/// True when `config` runs the v2 engine: switched on, configured, protocol 2.
///
/// Every surface that starts
/// a runner, records a request or binds the TUI asks this; a switched-off
/// block keeps its binding but syncs nothing. [`Protocol::of`] alone still
/// routes the read-only and downgrade paths.
#[must_use]
pub fn engine_active(config: &SyncConfig) -> bool {
    config.is_configured() && Protocol::of(config) == Protocol::V2
}

/// The `sync` block of `workspace`'s record in `store`; the default (sync
/// off) when the record or the block is missing or unreadable.
#[must_use]
pub fn sync_config_in(store: &RegistryStore, workspace: &WorkspaceContext) -> SyncConfig {
    crate::env::load_map_for(store, workspace)
        .get("sync")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

/// The protocol `workspace`'s record in the machine registry names.
#[must_use]
pub fn protocol_of_workspace(workspace: &WorkspaceContext) -> Protocol {
    Protocol::of(&sync_config_in(&RegistryStore::real(), workspace))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(json: &str) -> SyncConfig {
        serde_json::from_str(json).expect("a sync block")
    }

    #[test]
    fn protocol_is_v2_only_for_2() {
        assert_eq!(Protocol::of(&block("{}")), Protocol::Legacy);
        assert_eq!(Protocol::of(&block(r#"{"protocol":1}"#)), Protocol::Legacy);
        assert_eq!(Protocol::of(&block(r#"{"protocol":3}"#)), Protocol::Legacy);
        assert_eq!(Protocol::of(&block(r#"{"protocol":2}"#)), Protocol::V2);
    }

    #[test]
    fn the_engine_runs_only_for_a_switched_on_protocol_2_block() {
        let on = r#"{"enabled":true,"b2_bucket":"b","protocol":2}"#;
        assert!(engine_active(&block(on)));
        assert!(!engine_active(&block(
            r#"{"enabled":false,"b2_bucket":"b","protocol":2}"#
        )));
        assert!(!engine_active(&block(r#"{"enabled":false,"protocol":2}"#)));
        assert!(!engine_active(&block(r#"{"enabled":true,"protocol":2}"#)));
        assert!(!engine_active(&block(
            r#"{"enabled":true,"b2_bucket":"b","protocol":1}"#
        )));
    }

    #[test]
    fn the_workspace_protocol_comes_from_its_registry_record() {
        let home = tempfile::tempdir().expect("a home");
        let root = home.path().join("family");
        std::fs::create_dir_all(&root).expect("the root");
        let id = crate::workspace::WorkspaceId::new();
        let name = crate::workspace::WorkspaceName::parse("family").expect("a name");
        let workspace =
            WorkspaceContext::new(home.path(), id, name.clone(), &root, "pablo", home.path())
                .expect("a context");
        let store = RegistryStore::from_path(home.path().join("config/brain/env.json"));
        let mut env = serde_json::Map::new();
        env.insert(
            "sync".to_owned(),
            serde_json::json!({"enabled": true, "protocol": 2, "v2_path": "store"}),
        );
        store
            .replace(&crate::workspace::MachineRegistry {
                schema_version: crate::workspace::REGISTRY_SCHEMA_VERSION,
                default_workspace: name.clone(),
                workspaces: std::collections::BTreeMap::from([(
                    name,
                    crate::workspace::WorkspaceRecord {
                        workspace_id: id,
                        root,
                        aliases: std::collections::BTreeSet::new(),
                        local_user_id: "pablo".to_owned(),
                        receiver_enabled: false,
                        env,
                    },
                )]),
                env: serde_json::Map::new(),
            })
            .expect("the registry");

        let config = sync_config_in(&store, &workspace);
        assert_eq!(Protocol::of(&config), Protocol::V2);
        assert_eq!(config.v2_path.as_deref(), Some("store"));
    }
}
