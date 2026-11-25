//! The legacy tree beside the store (plan unit M6.2, contract 5.7): listed,
//! read, copied from and, for its workspace manifest only, written.
//!
//! The listing runs as an async `operations/list` job that this call polls:
//! rclone answers a listing only once it has walked the whole tree, which on
//! a large bucket outlasts the 30 s read timeout of one rc call. The store's
//! own prefix is excluded by a filter, so its objects are never walked.

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{RcloneDaemon, jobs, rc, split};
use crate::remote::{JobId, RemoteEntry, RemoteError};

/// How long a listing of the legacy tree may take.
const LIST_LIMIT: Duration = Duration::from_secs(600);
/// How often the listing job is polled.
const LIST_POLL: Duration = Duration::from_millis(100);

impl RcloneDaemon {
    fn legacy_fs(&self) -> Result<&str, RemoteError> {
        self.legacy_fs
            .as_deref()
            .ok_or_else(|| RemoteError::Other("this daemon has no legacy root".to_owned()))
    }

    pub(super) fn legacy_list(&self) -> Result<Vec<RemoteEntry>, RemoteError> {
        let legacy = self.legacy_fs()?;
        let mut opt = rc::list_opt();
        opt["recurse"] = Value::Bool(true);
        let mut body = json!({"fs": legacy, "remote": "", "opt": opt});
        if let Some(prefix) = store_prefix(legacy, &self.fs) {
            body["_filter"] = json!({"ExcludeRule": [format!("/{}/**", escape(&prefix))]});
        }
        let job = self.start_job("operations/list", body)?;
        let deadline = Instant::now() + LIST_LIMIT;
        loop {
            let status = self.rc_raw("job/status", &json!({"jobid": job.0}))?;
            if jobs::finished(&status) {
                return listed(&status);
            }
            if Instant::now() >= deadline {
                let _ = self.rc_raw("job/stop", &json!({"jobid": job.0}));
                return Err(RemoteError::Unavailable(format!(
                    "listing the legacy tree took longer than {LIST_LIMIT:?}"
                )));
            }
            thread::sleep(LIST_POLL);
        }
    }

    pub(super) fn legacy_stat(&self, key: &str) -> Result<Option<RemoteEntry>, RemoteError> {
        let body = json!({"fs": self.legacy_fs()?, "remote": key, "opt": rc::list_opt()});
        let reply = self.rc_raw("operations/stat", &body)?;
        match reply.get("item") {
            None | Some(Value::Null) => Ok(None),
            Some(item) => rc::entry(item).map(Some),
        }
    }

    /// Not verified on a remote without hashes: an object's key names its
    /// SHA-256, and genesis copies only what it matched.
    pub(super) fn legacy_copy(&self, legacy_key: &str, key: &str) -> Result<JobId, RemoteError> {
        self.start_job(
            "operations/copyfile",
            json!({
                "srcFs": self.legacy_fs()?, "srcRemote": legacy_key,
                "dstFs": self.fs, "dstRemote": key, "_config": rc::immutable(),
            }),
        )
    }

    pub(super) fn legacy_get(&self, legacy_key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        let (dir, name) = split(dest)?;
        self.start_job(
            "operations/copyfile",
            json!({
                "srcFs": self.legacy_fs()?, "srcRemote": legacy_key,
                "dstFs": dir, "dstRemote": name, "_config": rc::always(),
            }),
        )
    }

    pub(super) fn legacy_put(&self, src: &Path, legacy_key: &str) -> Result<JobId, RemoteError> {
        let (dir, name) = split(src)?;
        self.start_job(
            "operations/copyfile",
            json!({
                "srcFs": dir, "srcRemote": name,
                "dstFs": self.legacy_fs()?, "dstRemote": legacy_key, "_config": rc::always(),
            }),
        )
    }
}

/// The entries of a finished listing job. A legacy root that does not exist
/// is empty.
fn listed(status: &Value) -> Result<Vec<RemoteEntry>, RemoteError> {
    if status.get("success").and_then(Value::as_bool) != Some(true) {
        let error = status
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("the listing failed");
        if error.contains("directory not found") {
            return Ok(Vec::new());
        }
        return Err(RemoteError::Other(format!(
            "listing the legacy tree: {error}"
        )));
    }
    let items = status
        .pointer("/output/list")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut entries = items.iter().map(rc::entry).collect::<Result<Vec<_>, _>>()?;
    entries.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(entries)
}

/// The store's root relative to the legacy root, when it lies inside it:
/// `brain-sync-v2` for `BRAIN:bucket/path` and `BRAIN:bucket/path/brain-sync-v2`.
fn store_prefix(legacy: &str, store: &str) -> Option<String> {
    let rest = if legacy.ends_with(':') || legacy.ends_with('/') {
        store.strip_prefix(legacy)?
    } else {
        store.strip_prefix(legacy)?.strip_prefix('/')?
    };
    let rest = rest.trim_matches('/');
    (!rest.is_empty()).then(|| rest.to_owned())
}

/// `text` with rclone's glob characters escaped.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '{' | '}' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_store_prefix_is_found_inside_the_legacy_root() {
        let prefix = |legacy, store| store_prefix(legacy, store);
        assert_eq!(
            prefix("BRAIN:bucket/path", "BRAIN:bucket/path/brain-sync-v2").as_deref(),
            Some("brain-sync-v2")
        );
        assert_eq!(
            prefix("BRAINCRYPT:", "BRAINCRYPT:brain-sync-v2").as_deref(),
            Some("brain-sync-v2")
        );
        assert_eq!(prefix("/tmp/r", "/tmp/r/a/b").as_deref(), Some("a/b"));
        assert_eq!(prefix("BRAIN:bucket/path", "BRAIN:bucket/pathology"), None);
        assert_eq!(prefix("BRAIN:bucket", "BRAIN:other/brain-sync-v2"), None);
        assert_eq!(escape("odd[name]*"), "odd\\[name\\]\\*");
    }

    #[test]
    fn a_failed_listing_of_a_missing_root_is_empty() {
        let missing = json!({"finished": true, "success": false, "error": "directory not found"});
        assert_eq!(listed(&missing), Ok(Vec::new()));
        let broken = json!({"finished": true, "success": false, "error": "boom"});
        assert!(listed(&broken).is_err());
        let found = json!({"finished": true, "success": true, "output": {"list": [
            {"Path": "b.md", "Size": 1, "ModTime": "2025-01-01T00:00:00Z"},
            {"Path": "a.md", "Size": 2, "ModTime": "2025-01-01T00:00:00Z", "Hashes": {"sha1": "ab"}},
        ]}});
        let keys: Vec<String> = listed(&found)
            .expect("entries")
            .into_iter()
            .map(|entry| entry.key)
            .collect();
        assert_eq!(keys, vec!["a.md", "b.md"]);
    }
}
