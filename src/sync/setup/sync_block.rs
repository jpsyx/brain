//! The `sync` block setup writes (plan unit M5.9, clarification C10): the
//! existing block with the keys setup owns set and every other key kept,
//! then bound to the new engine.

use serde_json::{Map, Value, json};

use crate::sync::config::SyncConfig;

/// `existing` with the nine keys setup owns: `enabled`, the three values it
/// asked for, and the remote's path and crypt settings as they were. Every
/// other key, tuning or unknown, is kept.
#[must_use]
pub(super) fn sync_block(
    bucket: &str,
    key_id: &str,
    app_key: &str,
    existing: &impl serde::Serialize,
) -> Value {
    let mut block = match serde_json::to_value(existing) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let typed: SyncConfig =
        serde_json::from_value(Value::Object(block.clone())).unwrap_or_default();
    for (key, value) in [
        ("enabled", json!(true)),
        ("b2_bucket", json!(bucket)),
        ("b2_path", json!(typed.b2_path)),
        ("b2_key_id", json!(key_id)),
        ("b2_app_key", json!(app_key)),
        ("crypt_password", json!(typed.crypt_password)),
        ("crypt_password2", json!(typed.crypt_password2)),
        (
            "crypt_filename_encryption",
            json!(typed.crypt_filename_encryption),
        ),
        (
            "crypt_directory_name_encryption",
            json!(typed.crypt_directory_name_encryption),
        ),
    ] {
        block.insert(key.to_owned(), value);
    }
    Value::Object(block)
}

/// Binds `block` to the new engine: `protocol` 2, the store's path (kept
/// when chosen, `brain-sync-v2` otherwise), and that path in `exclude`
/// once, so a legacy sync never treats the store as files (C21).
pub(super) fn bind_v2(block: &mut Value) {
    crate::sync::v2::binding::bind(block);
}
