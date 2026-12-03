//! Where the TUI reads its workspace's sync binding (M7.6 B2, spec 3.1).
//! One `stat` per poll; the registry is read only when its modification
//! time, size or inode changed. Anything that cannot be read is no answer,
//! so a transient error never switches sync off.

use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::time::SystemTime;

use super::mode::SyncMode;
use crate::sync::config::SyncConfig;
use crate::workspace::{RegistryStore, WorkspaceContext};

/// What the TUI asks about its workspace's binding.
pub(crate) trait SyncModeSource: Send {
    /// The workspace's mode in the registry at `registry`, when it changed
    /// since the last answer. `None` when it did not change, or cannot be
    /// read, parsed or found.
    fn read(&mut self, registry: &Path, workspace: &WorkspaceContext) -> Option<SyncMode>;
}

/// The machine registry on disk.
#[derive(Default)]
pub(crate) struct RegistrySyncModeSource {
    seen: Option<Stamp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
    inode: u64,
}

impl SyncModeSource for RegistrySyncModeSource {
    fn read(&mut self, registry: &Path, workspace: &WorkspaceContext) -> Option<SyncMode> {
        let metadata = std::fs::metadata(registry).ok()?;
        let stamp = Stamp {
            modified: metadata.modified().ok(),
            len: metadata.len(),
            inode: metadata.ino(),
        };
        if self.seen == Some(stamp) {
            return None;
        }
        let mode = mode_in(registry, workspace)?;
        self.seen = Some(stamp);
        Some(mode)
    }
}

/// `workspace`'s mode in the registry at `path`: `Off` without a `sync`
/// block; `None` when the registry cannot be read or parsed, does not hold
/// this workspace by name and UUID, or its `sync` block does not parse.
fn mode_in(path: &Path, workspace: &WorkspaceContext) -> Option<SyncMode> {
    let registry = RegistryStore::load_from(path).ok()?;
    let selected = registry.select(Some(workspace.name().as_str())).ok()?;
    if selected.record().workspace_id != workspace.id() {
        return None;
    }
    selected
        .record()
        .env
        .get("sync")
        .map_or(Some(SyncMode::Off), |block| {
            serde_json::from_value::<SyncConfig>(block.clone())
                .ok()
                .map(|config| SyncMode::of(&config))
        })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use super::*;
    use crate::workspace::{
        MachineRegistry, REGISTRY_SCHEMA_VERSION, RegistryStore, WorkspaceId, WorkspaceName,
        WorkspaceRecord,
    };

    fn workspace(home: &Path) -> WorkspaceContext {
        WorkspaceContext::new(
            home,
            WorkspaceId::parse("e806258e-491a-436d-9db4-a5ca9903e0d4").expect("a UUID"),
            WorkspaceName::parse("family").expect("a name"),
            &home.join("family"),
            "pablo",
            home,
        )
        .expect("a context")
    }

    fn write_registry(path: &Path, workspace: &WorkspaceContext, sync: Option<serde_json::Value>) {
        let mut env = serde_json::Map::new();
        if let Some(sync) = sync {
            env.insert("sync".to_owned(), sync);
        }
        RegistryStore::from_path(path.to_path_buf())
            .replace(&MachineRegistry {
                schema_version: REGISTRY_SCHEMA_VERSION,
                default_workspace: workspace.name().clone(),
                workspaces: BTreeMap::from([(
                    workspace.name().clone(),
                    WorkspaceRecord {
                        workspace_id: workspace.id(),
                        root: workspace.root().to_path_buf(),
                        aliases: BTreeSet::new(),
                        local_user_id: "pablo".to_owned(),
                        receiver_enabled: false,
                        env,
                    },
                )]),
                env: serde_json::Map::new(),
            })
            .expect("the registry");
    }

    fn legacy() -> serde_json::Value {
        serde_json::json!({"enabled": true, "b2_bucket": "fixture"})
    }

    fn engine() -> serde_json::Value {
        serde_json::json!({"enabled": true, "b2_bucket": "fixture", "protocol": 2})
    }

    #[test]
    fn the_registry_source_answers_once_per_change() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = workspace(home.path());
        let path = home.path().join("env.json");
        let mut source = RegistrySyncModeSource::default();
        write_registry(&path, &workspace, Some(legacy()));

        assert_eq!(source.read(&path, &workspace), Some(SyncMode::Legacy));
        assert_eq!(source.read(&path, &workspace), None, "an unchanged stamp reads nothing");

        write_registry(&path, &workspace, Some(engine()));
        assert_eq!(source.read(&path, &workspace), Some(SyncMode::Engine));
        write_registry(&path, &workspace, None);
        assert_eq!(source.read(&path, &workspace), Some(SyncMode::Off), "no block is Off");
    }

    #[test]
    fn an_unreadable_registry_keeps_the_mode() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = workspace(home.path());
        let path = home.path().join("env.json");
        let mut source = RegistrySyncModeSource::default();
        assert_eq!(source.read(&path, &workspace), None, "a missing registry");

        write_registry(&path, &workspace, Some(engine()));
        assert_eq!(source.read(&path, &workspace), Some(SyncMode::Engine));

        std::fs::write(&path, b"{ not json").expect("a broken registry");
        assert_eq!(source.read(&path, &workspace), None, "no answer, so no change");
        assert_eq!(source.read(&path, &workspace), None, "still none");

        write_registry(&path, &workspace, Some(serde_json::json!({"enabled": "yes"})));
        assert_eq!(source.read(&path, &workspace), None, "a block that does not parse (D11)");

        write_registry(&path, &workspace, Some(legacy()));
        assert_eq!(source.read(&path, &workspace), Some(SyncMode::Legacy), "read again once fixed");
    }
}
