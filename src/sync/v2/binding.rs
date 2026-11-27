//! The `sync` block keys that bind a workspace to the new engine. Pure.
//!
//! `brain sync setup` binds the workspace it configures (plan unit M5.9).
//! The startup migration binds every complete legacy block and unbinds them
//! again on a downgrade (unit M6.1, design 5). Both keep the store's
//! `/<v2_path>/**` in `exclude`, so a legacy sync, by any version, never
//! treats the store as workspace files (clarification C21).

use serde_json::{Map, Value, json};

use super::remote::DEFAULT_V2_PATH;
use crate::sync::config::{SyncConfig, SyncConfigInspection};

/// The `protocol` key and value that select the new engine.
const PROTOCOL: &str = "protocol";
const V2_PATH: &str = "v2_path";
const EXCLUDE: &str = "exclude";

/// The exclude pattern that keeps a legacy sync off the store at `path`.
#[must_use]
pub fn store_exclude(path: &str) -> String {
    format!("/{path}/**")
}

/// The block's store prefix: `v2_path` without surrounding whitespace or
/// slashes, or the default when that leaves nothing.
fn store_path(map: &Map<String, Value>) -> String {
    map.get(V2_PATH)
        .and_then(Value::as_str)
        .map(|path| path.trim().trim_matches('/'))
        .filter(|path| !path.is_empty())
        .unwrap_or(DEFAULT_V2_PATH)
        .to_owned()
}

/// Adds the store's exclude to `map` unless it is there. Returns whether it
/// was added. An `exclude` that is not a list is left alone.
fn ensure_store_exclude(map: &mut Map<String, Value>) -> bool {
    let pattern = store_exclude(&store_path(map));
    match map.entry(EXCLUDE).or_insert_with(|| json!([])) {
        Value::Array(exclude) if !exclude.iter().any(|item| item.as_str() == Some(&pattern)) => {
            exclude.push(json!(pattern));
            true
        }
        _ => false,
    }
}

/// Binds `block` to the new engine whatever it said before: `protocol` 2,
/// the store's path (kept when chosen, `brain-sync-v2` otherwise), and that
/// path in `exclude` once. Setup's rule.
pub fn bind(block: &mut Value) {
    let Some(map) = block.as_object_mut() else {
        return;
    };
    map.insert(PROTOCOL.to_owned(), json!(brain_sync::PROTOCOL));
    let path = store_path(map);
    map.insert(V2_PATH.to_owned(), json!(path));
    ensure_store_exclude(map);
}

/// The startup migration's rule. Returns whether the block changed.
///
/// A block that is enabled and complete gains the store's exclude once
/// whatever its `protocol`, and is bound as [`bind`] does when it has no
/// `protocol` key at all: a `protocol` of any value, `1` included, is the
/// user's and stays. Any other block is left alone. A block with no
/// `v2_path` is bound to `remembered`, the store a downgrade unbound it
/// from (M6 review), when there is one.
pub fn bind_ready(block: &mut Value, remembered: Option<&str>) -> bool {
    if !matches!(
        SyncConfig::inspect_value(Some(block)),
        SyncConfigInspection::Ready(_)
    ) {
        return false;
    }
    let Some(map) = block.as_object_mut() else {
        return false;
    };
    if map.contains_key(PROTOCOL) {
        return ensure_store_exclude(map);
    }
    if let Some(path) = remembered.filter(|_| !map.contains_key(V2_PATH)) {
        map.insert(V2_PATH.to_owned(), json!(path));
    }
    bind(block);
    true
}

/// The store `block` is bound to, for a downgrade to remember.
#[must_use]
pub fn bound_store(block: &Value) -> Option<String> {
    is_bound(block)
        .then(|| block.as_object().map(store_path))
        .flatten()
}

/// True when `block` selects the new engine.
#[must_use]
pub fn is_bound(block: &Value) -> bool {
    block.get(PROTOCOL).and_then(Value::as_u64) == Some(u64::from(brain_sync::PROTOCOL))
}

/// True when `block` selects the new engine once this binary has started.
///
/// That is a bound block, or one [`bind_ready`] binds (ready, with no
/// `protocol` key). A start-up writer that runs before the binding
/// migration asks this rather than [`is_bound`] (plan unit M6.7d).
#[must_use]
pub fn bound_at_start(block: &Value) -> bool {
    is_bound(block)
        || (block.get(PROTOCOL).is_none()
            && matches!(
                SyncConfig::inspect_value(Some(block)),
                SyncConfigInspection::Ready(_)
            ))
}

/// Removes the binding, `protocol` and `v2_path`, from a bound block and
/// keeps everything else, the store's exclude included. Returns whether the
/// block changed.
pub fn unbind(block: &mut Value) -> bool {
    if !is_bound(block) {
        return false;
    }
    let Some(map) = block.as_object_mut() else {
        return false;
    };
    map.remove(PROTOCOL);
    map.remove(V2_PATH);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(extra: &Value) -> Value {
        let mut block = json!({
            "enabled": true, "b2_bucket": "b", "b2_path": "", "b2_key_id": "k", "b2_app_key": "a",
        });
        for (key, value) in extra.as_object().expect("an object") {
            block[key] = value.clone();
        }
        block
    }

    #[test]
    fn a_ready_block_without_a_protocol_is_bound_once() {
        let mut block = ready(&json!({"exclude": ["**/tmp/**"], "future": 1}));
        assert!(bind_ready(&mut block, None));
        assert_eq!(block["protocol"], 2);
        assert_eq!(block["v2_path"], DEFAULT_V2_PATH);
        assert_eq!(block["exclude"], json!(["**/tmp/**", "/brain-sync-v2/**"]));
        assert_eq!(block["future"], 1);
        let bound = block.clone();
        assert!(
            !bind_ready(&mut block, None),
            "binding twice changes nothing"
        );
        assert_eq!(block, bound);
    }

    #[test]
    fn a_chosen_store_path_is_kept_and_normalized() {
        let mut block = ready(&json!({"v2_path": " /store/ "}));
        assert!(bind_ready(&mut block, Some("remembered")));
        assert_eq!(block["v2_path"], "store", "the block's own path wins");
        assert_eq!(block["exclude"], json!(["/store/**"]));
        assert_eq!(bound_store(&block).as_deref(), Some("store"));
    }

    #[test]
    fn a_remembered_store_path_binds_a_block_without_one() {
        let mut block = ready(&json!({"exclude": ["/store/**"]}));
        assert!(bind_ready(&mut block, Some("store")));
        assert_eq!(block["v2_path"], "store");
        assert_eq!(block["exclude"], json!(["/store/**"]));
        assert_eq!(bound_store(&ready(&json!({}))), None, "not bound");
    }

    #[test]
    fn an_explicit_protocol_only_gains_the_exclude() {
        for protocol in [json!(1), json!(2), json!(3), Value::Null] {
            let mut block = ready(&json!({"protocol": protocol}));
            assert!(bind_ready(&mut block, Some("store")), "{protocol}");
            assert_eq!(block["protocol"], protocol);
            assert!(block.get("v2_path").is_none());
            assert_eq!(block["exclude"], json!(["/brain-sync-v2/**"]));
            assert!(!bind_ready(&mut block, None), "{protocol}");
        }
    }

    #[test]
    fn a_block_that_is_not_ready_is_left_alone() {
        for block in [
            json!({}),
            json!({"enabled": false, "b2_bucket": "b"}),
            json!({"enabled": true, "b2_bucket": "b"}),
            json!({"enabled": true, "b2_bucket": "b", "b2_key_id": "k", "b2_app_key": "a"}),
            ready(&json!({"exclude": "not a list"})),
            json!("not an object"),
        ] {
            let mut changed = block.clone();
            assert!(!bind_ready(&mut changed, None), "{block}");
            assert_eq!(changed, block);
        }
    }

    #[test]
    fn a_block_the_start_binds_is_the_new_engines_at_start() {
        assert!(bound_at_start(&ready(&json!({}))), "the start binds it");
        assert!(bound_at_start(&ready(&json!({"protocol": 2}))), "bound");
        for block in [
            ready(&json!({"protocol": 1})),
            ready(&json!({"protocol": null})),
            ready(&json!({"enabled": false})),
            json!({"enabled": true, "b2_bucket": "b"}),
            json!({}),
        ] {
            assert!(!bound_at_start(&block), "{block}");
        }
    }

    #[test]
    fn unbinding_keeps_the_exclude_and_every_other_key() {
        let mut block = ready(&json!({"debounce_ms": 200}));
        bind_ready(&mut block, None);
        assert!(unbind(&mut block));
        assert!(block.get("protocol").is_none());
        assert!(block.get("v2_path").is_none());
        assert_eq!(block["exclude"], json!(["/brain-sync-v2/**"]));
        assert_eq!(block["debounce_ms"], 200);
        assert!(!unbind(&mut block), "an unbound block is left alone");
        let mut pinned = ready(&json!({"protocol": 1}));
        assert!(!unbind(&mut pinned));
        assert_eq!(pinned["protocol"], 1);
    }
}
