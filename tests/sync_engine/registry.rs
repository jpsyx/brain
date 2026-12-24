//! Reading and changing a Mac's workspace record in its machine registry,
//! re-exported from `support`.

use brain::workspace::{RegistryStore, WorkspaceName, WorkspaceRecord};

use super::support::{Mac, WORKSPACE};

/// Changes `mac`'s workspace record in its registry.
pub fn edit_record(mac: &Mac, edit: impl FnOnce(&mut WorkspaceRecord)) {
    let path = mac.config.join("brain/env.json");
    let mut registry = RegistryStore::load_readable(&path).expect("the registry");
    let name = WorkspaceName::parse(WORKSPACE).expect("the workspace name");
    edit(registry.workspaces.get_mut(&name).expect("the workspace"));
    RegistryStore::from_path(path)
        .replace(&registry)
        .expect("the registry");
}

fn sync_object(record: &mut WorkspaceRecord) -> &mut serde_json::Map<String, serde_json::Value> {
    record
        .env
        .get_mut("sync")
        .and_then(serde_json::Value::as_object_mut)
        .expect("a sync block")
}

/// Sets `key` in `mac`'s `sync` block.
pub fn set_sync(mac: &Mac, key: &str, value: serde_json::Value) {
    edit_record(mac, |record| {
        sync_object(record).insert(key.to_owned(), value);
    });
}

/// `mac`'s `sync` block as the registry holds it.
pub fn sync_block(mac: &Mac) -> serde_json::Value {
    let registry =
        RegistryStore::load_readable(&mac.config.join("brain/env.json")).expect("the registry");
    let name = WorkspaceName::parse(WORKSPACE).expect("the workspace name");
    registry.workspaces[&name]
        .env
        .get("sync")
        .cloned()
        .unwrap_or_default()
}

/// Removes `key` from `mac`'s `sync` block: without `protocol`, a Mac is
/// configured for the legacy engine and not yet bound.
pub fn remove_sync(mac: &Mac, key: &str) {
    edit_record(mac, |record| {
        sync_object(record).remove(key);
    });
}
