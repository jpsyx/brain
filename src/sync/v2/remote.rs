//! The rclone daemon's view of a workspace's remote.
//!
//! Plan unit M5.1, contract 5.7. The v2 store lives under `v2_path` inside
//! the legacy sync root, reached through the same `BRAIN:` or `BRAINCRYPT:`
//! remote.

use std::path::{Path, PathBuf};

use brain_sync::remote::daemon::DaemonSpec;

use crate::sync::config::SyncConfig;
use crate::sync::remote::build_remote;

/// The store's prefix when the `sync` block names none.
pub const DEFAULT_V2_PATH: &str = "brain-sync-v2";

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
    let remote = build_remote(sync);
    let path = v2_path(sync);
    let (fs, legacy_fs) = if sync.crypt_enabled() {
        (format!("BRAINCRYPT:{path}"), "BRAINCRYPT:".to_owned())
    } else {
        (format!("{}/{path}", remote.arg), remote.arg)
    };
    DaemonSpec {
        rclone,
        env: remote.env,
        fs,
        legacy_fs: Some(legacy_fs),
        state_dir: state_dir.to_path_buf(),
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
    fn an_empty_v2_path_is_the_default() {
        assert_eq!(v2_path(&sync(r#"{"v2_path":" / "}"#)), DEFAULT_V2_PATH);
        assert_eq!(v2_path(&sync("{}")), DEFAULT_V2_PATH);
    }
}
