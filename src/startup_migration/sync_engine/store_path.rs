//! The store a downgrade unbound a workspace from (M6 milestone review).
//!
//! `down` removes `protocol` and `v2_path` from the `sync` block but keeps
//! the engine's state, whose ledger marks blobs uploaded under that store.
//! It writes the store's path into the state directory first, and `up`
//! binds the workspace to it again, so upgrading after a downgrade never
//! points a kept ledger at another store.

use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result};

/// The record's file name in the workspace's `sync-v2` state directory.
const FILE: &str = "store-path";

/// Records `path` as the store `state`'s workspace was bound to.
///
/// # Errors
///
/// When the state directory or the record cannot be written.
pub(super) fn remember(state: &Path, path: &str) -> Result<()> {
    let file = state.join(FILE);
    fs::create_dir_all(state)
        .and_then(|()| fs::write(&file, format!("{path}\n")))
        .with_context(|| format!("write {}", file.display()))
}

/// The store a downgrade recorded for `state`'s workspace, if any. A record
/// that cannot be read is none: the default store is bound.
pub(super) fn recall(state: &Path) -> Option<String> {
    fs::read_to_string(state.join(FILE))
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|path| !path.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remembered_path_is_recalled() {
        let dir = tempfile::tempdir().expect("a home");
        let state = dir.path().join("sync-v2");
        assert_eq!(recall(&state), None);
        remember(&state, "store").expect("remembered");
        assert_eq!(recall(&state).as_deref(), Some("store"));
    }
}
