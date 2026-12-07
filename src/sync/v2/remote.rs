//! The rclone daemon's view of a workspace's remote.
//!
//! Plan unit M5.1, contract 5.7. The v2 store lives under `v2_path` inside
//! the legacy sync root, reached through the same `BRAIN:` or `BRAINCRYPT:`
//! remote.

use std::path::{Path, PathBuf};

use brain_sync::remote::daemon::DaemonSpec;

use crate::sync::config::SyncConfig;
use crate::sync::remote::{Remote, build_remote};

/// The store's prefix when the `sync` block names none.
pub const DEFAULT_V2_PATH: &str = "brain-sync-v2";

/// The key, in the store, of the legacy workspace manifest genesis saved
/// before it raised that manifest's minimum version (plan milestone M6).
pub const LEGACY_MANIFEST: &str = "legacy-manifest.json";

/// The legacy tree's portable workspace manifest, relative to its root.
pub const WORKSPACE_MANIFEST: &str = ".config/workspace.json";

/// A workspace's rclone remote and the two roots inside it.
pub struct Roots {
    /// The remote's `RCLONE_CONFIG_*` variables and legacy root argument.
    pub remote: Remote,
    /// The v2 store's root, for example `BRAIN:bucket/path/brain-sync-v2`.
    pub store: String,
    /// The legacy tree's root, for example `BRAIN:bucket/path`.
    pub legacy: String,
}

/// Where `sync`'s store and legacy tree live.
#[must_use]
pub fn roots(sync: &SyncConfig) -> Roots {
    let remote = build_remote(sync);
    let path = v2_path(sync);
    let (store, legacy) = if sync.crypt_enabled() {
        (format!("BRAINCRYPT:{path}"), "BRAINCRYPT:".to_owned())
    } else {
        (format!("{}/{path}", remote.arg), remote.arg.clone())
    };
    Roots {
        remote,
        store,
        legacy,
    }
}

/// `key` inside the rclone root `fs`.
#[must_use]
pub fn join(fs: &str, key: &str) -> String {
    if fs.ends_with(':') {
        format!("{fs}{key}")
    } else {
        format!("{fs}/{key}")
    }
}

/// The store's prefix inside the remote root, without slashes at its ends.
#[must_use]
pub fn v2_path(sync: &SyncConfig) -> String {
    sync.v2_path
        .as_deref()
        .map(|path| path.trim().trim_matches('/'))
        .filter(|path| !path.is_empty())
        .unwrap_or(DEFAULT_V2_PATH)
        .to_owned()
}

/// The daemon for `sync`'s remote, run from `rclone` with its state in
/// `state_dir`. The credentials stay in `env`, for the daemon only.
#[must_use]
pub fn daemon_spec(sync: &SyncConfig, state_dir: &Path, rclone: PathBuf) -> DaemonSpec {
    let Roots {
        remote,
        store,
        legacy,
    } = roots(sync);
    DaemonSpec {
        rclone,
        env: remote.env,
        fs: store,
        legacy_fs: Some(legacy),
        state_dir: state_dir.to_path_buf(),
        log: super::log_sink(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sync(json: &str) -> SyncConfig {
        serde_json::from_str(json).expect("a sync block")
    }

    #[test]
    fn fs_strings_for_plain_and_crypt() {
        let state = Path::new("/state");
        let rclone = PathBuf::from("/bin/rclone");
        let plain = sync(
            r#"{"enabled":true,"b2_bucket":"bucket","b2_path":"/sub/dir/","b2_key_id":"K","b2_app_key":"A"}"#,
        );
        let spec = daemon_spec(&plain, state, rclone.clone());
        assert_eq!(spec.fs, "BRAIN:bucket/sub/dir/brain-sync-v2");
        assert_eq!(spec.legacy_fs.as_deref(), Some("BRAIN:bucket/sub/dir"));
        assert_eq!(spec.env, build_remote(&plain).env);
        assert_eq!(spec.rclone, rclone);
        assert_eq!(spec.state_dir, state);

        let named = sync(r#"{"enabled":true,"b2_bucket":"bucket","v2_path":"/other/"}"#);
        let spec = daemon_spec(&named, state, rclone.clone());
        assert_eq!(spec.fs, "BRAIN:bucket/other");
        assert_eq!(spec.legacy_fs.as_deref(), Some("BRAIN:bucket"));

        let crypt = sync(
            r#"{"enabled":true,"b2_bucket":"bucket","b2_path":"p","crypt_password":"secret"}"#,
        );
        let spec = daemon_spec(&crypt, state, rclone);
        assert_eq!(spec.fs, "BRAINCRYPT:brain-sync-v2");
        assert_eq!(spec.legacy_fs.as_deref(), Some("BRAINCRYPT:"));
        assert_eq!(spec.env, build_remote(&crypt).env);
        assert!(!spec.fs.contains("secret"));
    }

    #[test]
    fn keys_join_a_root_with_or_without_a_path() {
        assert_eq!(join("BRAINCRYPT:", "a/b.json"), "BRAINCRYPT:a/b.json");
        assert_eq!(join("BRAIN:bucket", "a/b.json"), "BRAIN:bucket/a/b.json");
        let crypt = roots(&sync(r#"{"b2_bucket":"bucket","crypt_password":"secret"}"#));
        assert_eq!(
            join(&crypt.store, LEGACY_MANIFEST),
            "BRAINCRYPT:brain-sync-v2/legacy-manifest.json"
        );
        assert_eq!(
            join(&crypt.legacy, WORKSPACE_MANIFEST),
            "BRAINCRYPT:.config/workspace.json"
        );
    }

    #[test]
    fn an_empty_v2_path_is_the_default() {
        assert_eq!(v2_path(&sync(r#"{"v2_path":" / "}"#)), DEFAULT_V2_PATH);
        assert_eq!(v2_path(&sync("{}")), DEFAULT_V2_PATH);
    }
}
