//! Explicit RFC 8089 `file://` plugin URI encoding and `OPENCODE_CONFIG_CONTENT`
//! plugin array merging for OpenCode.

use std::fmt::Write as _;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use serde_json::{Map, Value};

use crate::agent::AgentError;

/// Encode an absolute Unix filesystem path as an RFC 8089 `file://` URI,
/// percent-encoding every non-unreserved byte except `/`.
pub(crate) fn path_to_file_uri(path: &Path) -> Result<String, AgentError> {
    if !path.is_absolute() {
        return Err(AgentError::Frontend(
            "OpenCode plugin path must be absolute".to_owned(),
        ));
    }
    let bytes = path.as_os_str().as_bytes();
    let mut uri = String::with_capacity("file://".len() + bytes.len() + 16);
    uri.push_str("file://");
    for &byte in bytes {
        let unreserved = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/');
        if unreserved {
            uri.push(char::from(byte));
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    Ok(uri)
}

/// Merge the canonical `file://` URI for `plugin_path` into `config["plugin"]`
/// exactly once, preserving unrelated authorized entries in order and rejecting
/// conflicting `plugin` / `plugins` shapes.
pub(crate) fn merge_explicit_plugin(
    config: &mut Map<String, Value>,
    plugin_path: &Path,
) -> Result<String, AgentError> {
    if config.contains_key("plugins") {
        return Err(AgentError::Frontend(
            "conflicting `plugins` key in OpenCode configuration".to_owned(),
        ));
    }
    let canonical = std::fs::canonicalize(plugin_path).unwrap_or_else(|_| plugin_path.to_path_buf());
    let canonical_uri = path_to_file_uri(&canonical)?;
    let raw_uri = path_to_file_uri(plugin_path)?;

    let mut merged = Vec::new();
    let mut seen_target = false;
    if let Some(existing) = config.get("plugin") {
        let Some(entries) = existing.as_array() else {
            return Err(AgentError::Frontend(
                "malformed `plugin` entry in OpenCode configuration".to_owned(),
            ));
        };
        for item in entries {
            let Some(entry) = item.as_str() else {
                return Err(AgentError::Frontend(
                    "non-string entry in OpenCode `plugin` array".to_owned(),
                ));
            };
            let is_equivalent = entry == canonical_uri
                || entry == raw_uri
                || entry == canonical.to_string_lossy()
                || entry == plugin_path.to_string_lossy();
            if is_equivalent {
                if !seen_target {
                    merged.push(Value::String(canonical_uri.clone()));
                    seen_target = true;
                }
            } else {
                merged.push(Value::String(entry.to_owned()));
            }
        }
    }
    if !seen_target {
        merged.push(Value::String(canonical_uri.clone()));
    }
    config.insert("plugin".to_owned(), Value::Array(merged));
    Ok(canonical_uri)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn path_to_file_uri_percent_encodes_spaces_hash_query_percent_and_utf8() {
        let uri = path_to_file_uri(Path::new("/tmp/my brain/a#b?c%20/café.js"))
            .expect("encode uri");
        assert_eq!(
            uri,
            "file:///tmp/my%20brain/a%23b%3Fc%2520/caf%C3%A9.js"
        );
        assert!(path_to_file_uri(Path::new("relative/plugin.js")).is_err());
    }

    #[test]
    fn merge_explicit_plugin_deduplicates_equivalent_entries_and_rejects_conflicts() {
        let path = Path::new("/fixture/space dir/brain.js");
        let mut cfg = json!({
            "plugin": [
                "file:///other/plugin.js",
                "/fixture/space dir/brain.js",
                "file:///fixture/space%20dir/brain.js"
            ]
        })
        .as_object()
        .unwrap()
        .clone();
        let uri = merge_explicit_plugin(&mut cfg, path).expect("merge");
        assert_eq!(uri, "file:///fixture/space%20dir/brain.js");
        assert_eq!(
            cfg["plugin"],
            json!([
                "file:///other/plugin.js",
                "file:///fixture/space%20dir/brain.js"
            ])
        );

        let mut conflicting = json!({"plugins": ["x"]}).as_object().unwrap().clone();
        assert!(merge_explicit_plugin(&mut conflicting, path).is_err());
    }
}
