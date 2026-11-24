//! The one question the rest of Brain may ask about sync and locks.
//!
//! Plan unit M5.6, design D10 and 4.12. The legacy engine compares two
//! listings, so it needs a quiet workspace: skill installs, agent launches,
//! shares and setup take its lock or wait for it. The v2 engine needs none,
//! so for a workspace on protocol 2 every former user of that lock is told
//! "not needed" and takes nothing, tests nothing and waits for nothing.

use crate::sync::config::SyncConfig;
use crate::workspace::{RegistryStore, WorkspaceContext, WorkspaceRecord};

use super::Protocol;

/// Whether `workspace`'s sync needs a quiet workspace: true only for a
/// workspace still on the legacy protocol.
#[cfg(not(test))]
#[must_use]
pub fn needs_quiet(workspace: &WorkspaceContext) -> bool {
    needs_quiet_in(&RegistryStore::real(), workspace)
}

/// Unit tests never read the machine registry: a fixture binds its
/// workspace to protocol 2 with [`testing::bind_v2`].
#[cfg(test)]
#[must_use]
pub fn needs_quiet(workspace: &WorkspaceContext) -> bool {
    !testing::is_bound(workspace.root())
}

/// [`needs_quiet`] against the registry in `store`.
#[must_use]
pub fn needs_quiet_in(store: &RegistryStore, workspace: &WorkspaceContext) -> bool {
    needs_quiet_for(&super::sync_config_in(store, workspace))
}

/// [`needs_quiet`] for a registry record, for callers that hold one.
#[must_use]
pub fn needs_quiet_record(record: &WorkspaceRecord) -> bool {
    #[cfg(test)]
    if testing::is_bound(&record.root) {
        return false;
    }
    let config = record
        .env
        .get("sync")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    needs_quiet_for(&config)
}

/// [`needs_quiet`] for an already loaded `sync` block.
#[must_use]
pub fn needs_quiet_for(config: &SyncConfig) -> bool {
    Protocol::of(config) == Protocol::Legacy
}

/// Fixtures for the tests of every surface that asks [`needs_quiet`].
#[cfg(test)]
pub(crate) mod testing {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use crate::workspace::{WorkspaceContext, WorkspaceId};

    /// Bound workspace roots. A root is a test's own temporary directory,
    /// unlike a fixture's workspace ID, which several tests may share.
    static BOUND: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    pub(super) fn is_bound(root: &Path) -> bool {
        BOUND
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|bound| bound == root)
    }

    /// Binds a workspace to protocol 2 until dropped.
    pub(crate) struct V2Binding(PathBuf);

    impl Drop for V2Binding {
        fn drop(&mut self) {
            BOUND
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .retain(|id| *id != self.0);
        }
    }

    /// Treats `workspace` as one on protocol 2 while the binding lives.
    pub(crate) fn bind_v2(workspace: &WorkspaceContext) -> V2Binding {
        let root = workspace.root().to_path_buf();
        BOUND
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(root.clone());
        V2Binding(root)
    }

    /// What a legacy sync left behind: its lock, held for as long as this
    /// lives, and a `receiving` row in its journal.
    pub(crate) struct LegacySyncHeld {
        _guard: crate::sync::lock::Guard,
    }

    /// Takes `workspace`'s legacy `sync.lock` and records an interrupted
    /// receive in its legacy journal.
    pub(crate) fn hold_legacy_sync(workspace: &WorkspaceContext) -> LegacySyncHeld {
        hold_legacy_sync_at(workspace.paths(), workspace.id())
    }

    /// [`hold_legacy_sync`] for a workspace known by its paths and ID.
    pub(crate) fn hold_legacy_sync_at(
        paths: &crate::workspace::WorkspacePaths,
        id: WorkspaceId,
    ) -> LegacySyncHeld {
        std::fs::create_dir_all(paths.sync_lock().parent().expect("a sync directory"))
            .expect("the legacy sync directory");
        let guard = crate::sync::lock::try_acquire(&paths.sync_lock()).expect("the legacy lock");
        crate::sync::journal::Journal::open(&paths.sync_journal())
            .expect("the legacy journal")
            .begin_receive(&id.to_string(), "fixture")
            .expect("a receiving row");
        LegacySyncHeld { _guard: guard }
    }

    /// Whether the legacy journal still records `workspace`'s interrupted
    /// receive.
    pub(crate) fn still_receiving(workspace: &WorkspaceContext) -> bool {
        crate::sync::journal::Journal::receive_phase(
            &workspace.paths().sync_journal(),
            &workspace.id().to_string(),
        )
        .expect("the legacy journal")
            == Some(crate::sync::journal::ReceivePhase::Receiving)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{MachineRegistry, WorkspaceId, WorkspaceName};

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

    #[test]
    fn only_a_legacy_workspace_needs_quiet() {
        let block = |json: &str| serde_json::from_str::<SyncConfig>(json).expect("a block");
        assert!(needs_quiet_for(&block("{}")));
        assert!(needs_quiet_for(&block(r#"{"protocol":1}"#)));
        assert!(!needs_quiet_for(&block(r#"{"protocol":2}"#)));
        assert!(needs_quiet_record(&record(
            serde_json::json!({"enabled": true})
        )));
        assert!(!needs_quiet_record(&record(
            serde_json::json!({"protocol": 2})
        )));
        assert!(needs_quiet_record(&record(serde_json::json!(
            "not a block"
        ))));
    }

    #[test]
    fn the_registry_record_answers_for_a_context() {
        let home = tempfile::tempdir().expect("a home");
        let root = home.path().join("family");
        std::fs::create_dir_all(&root).expect("the root");
        let name = WorkspaceName::parse("family").expect("a name");
        let mut bound = record(serde_json::json!({"enabled": true, "protocol": 2}));
        bound.root.clone_from(&root);
        let workspace = WorkspaceContext::new(
            home.path(),
            bound.workspace_id,
            name.clone(),
            &root,
            "member",
            home.path(),
        )
        .expect("a context");
        let store = RegistryStore::from_path(home.path().join("config/brain/env.json"));
        assert!(needs_quiet_in(&store, &workspace), "no registry: legacy");
        store
            .replace(&MachineRegistry {
                schema_version: crate::workspace::REGISTRY_SCHEMA_VERSION,
                default_workspace: name.clone(),
                workspaces: std::collections::BTreeMap::from([(name, bound)]),
                env: serde_json::Map::new(),
            })
            .expect("the registry");
        assert!(!needs_quiet_in(&store, &workspace));
    }

    #[test]
    fn a_test_binding_lasts_as_long_as_it_lives() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = WorkspaceContext::new(
            home.path(),
            WorkspaceId::new(),
            WorkspaceName::parse("family").expect("a name"),
            home.path(),
            "member",
            home.path(),
        )
        .expect("a context");
        assert!(needs_quiet(&workspace));
        let binding = testing::bind_v2(&workspace);
        assert!(!needs_quiet(&workspace));
        drop(binding);
        assert!(needs_quiet(&workspace));
    }
}
