//! Whether Brain may write portable files of its own into a root on the new
//! engine yet (M5 backlog, M6 milestone review, clarification C16, decision E1).
//!
//! Brain writes a few portable files on its own: the access mode in
//! `.config/config.json`, the managed `AGENTS.md`, and the agent lifecycle
//! files (`.claude/settings.json`, `.claude/brain-hooks/*`,
//! `.codex/hooks.json`, `.brain/hooks/*`, `.opencode/plugins/brain.js`).
//! Written into a root whose ledger has not seen the remote, each would be
//! captured as a local version beside the remote's and, being newer, win on
//! every Mac. So until the ledger completed its first discover cycle, and
//! while a join it started still installs what the store holds, these writers
//! wait and write on a later command (or right after `brain sync` completes
//! first contact). Existing files are never touched before then either;
//! afterwards Brain adds only what the remote lacked without overwriting
//! customized copies the join installed.
//!
//! The managed package waits for an empty root only (see [`package_waits`]):
//! a root that already holds a workspace renders the same `AGENTS.md` as
//! every other Mac, which the join adopts, and deferring its publish would
//! race the sync installing another Mac's identical copy.

use std::path::Path;

use brain_sync::genesis::ledger_state;
use brain_sync::join::{JoinState, progress};

use super::Protocol;
use crate::sync::config::SyncConfig;
use crate::workspace::{WorkspaceContext, WorkspaceRecord};

/// True while `workspace`'s portable files must wait for first contact.
#[cfg(not(test))]
#[must_use]
pub fn awaiting(workspace: &WorkspaceContext) -> bool {
    let env = crate::env::load_map_for(&crate::workspace::RegistryStore::real(), workspace);
    awaiting_block(env.get("sync"), &workspace.paths().sync_v2_dir())
}

/// Unit tests never read the machine registry, and no fixture waits.
#[cfg(test)]
#[must_use]
pub const fn awaiting(_workspace: &WorkspaceContext) -> bool {
    false
}

/// [`awaiting`] for a registry record whose engine state is in `state_dir`.
#[must_use]
pub fn awaiting_record(record: &WorkspaceRecord, state_dir: &Path) -> bool {
    if cfg!(test) {
        return false;
    }
    awaiting_block(record.env.get("sync"), state_dir)
}

/// [`awaiting_for`] for a registry record's raw `sync` block, which this
/// binary's start-up may not have bound yet: a block it binds
/// ([`super::binding::bound_at_start`]) is the new engine's already. The
/// start-up migrations that write portable files, the skill refresh among
/// them, run before the one that binds it, and saw a legacy workspace that
/// never waits (plan unit M6.7d).
pub(crate) fn awaiting_block(block: Option<&serde_json::Value>, state_dir: &Path) -> bool {
    let Some(block) = block else {
        return false;
    };
    let mut config: SyncConfig = serde_json::from_value(block.clone()).unwrap_or_default();
    if super::binding::bound_at_start(block) {
        config.protocol = Some(brain_sync::PROTOCOL);
    }
    awaiting_for(&config, state_dir)
}

/// True while the managed package of the root at `root` must not be
/// published.
///
/// That is an empty root joining its sync before first contact
/// (`awaiting`), and afterwards until its owed seed is written
/// (`workspace::initialize::engine_seed`, with its mark in `state_dir`),
/// which waits for the runner to be idle with nothing left to install.
#[must_use]
pub fn package_waits(root: &Path, state_dir: &Path, awaiting: bool) -> bool {
    crate::workspace::seed_owed_at(state_dir)
        || (awaiting && crate::workspace::is_empty_workspace(root).unwrap_or(false))
}

/// True when `config` syncs through the new engine and the ledger in
/// `state_dir` has not made first contact, or its join still runs.
///
/// A ledger that cannot be read waits too. A workspace whose sync is off
/// never waits: no runner would ever make contact.
#[must_use]
pub fn awaiting_for(config: &SyncConfig, state_dir: &Path) -> bool {
    if !config.is_configured() || Protocol::of(config) != Protocol::V2 {
        return false;
    }
    let contacted = ledger_state(state_dir).is_ok_and(|state| state.contacted);
    let joining = progress(state_dir).map_or(true, |join| {
        join.is_some_and(|join| join.state == JoinState::Running)
    });
    !contacted || joining
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v2() -> SyncConfig {
        SyncConfig {
            enabled: true,
            b2_bucket: "fixture".to_owned(),
            b2_key_id: "fixture-id".to_owned(),
            b2_app_key: "fixture-key".to_owned(),
            protocol: Some(brain_sync::PROTOCOL),
            ..SyncConfig::default()
        }
    }

    #[test]
    fn a_v2_workspace_waits_until_its_ledger_made_contact() {
        let state = tempfile::tempdir().expect("a state directory");
        assert!(awaiting_for(&v2(), state.path()), "no ledger yet");
        let legacy = SyncConfig {
            protocol: None,
            ..v2()
        };
        assert!(!awaiting_for(&legacy, state.path()), "the legacy engine");
        let off = SyncConfig {
            enabled: false,
            ..v2()
        };
        assert!(!awaiting_for(&off, state.path()), "sync is off");
    }

    /// M6.7d: the start-up migrations that write portable files run before
    /// the one that binds a legacy block, so a block it binds waits as a
    /// bound one does; a block pinned to the legacy engine never waits.
    #[test]
    fn a_block_the_start_binds_waits_before_it_is_bound() {
        let state = tempfile::tempdir().expect("a state directory");
        let block = |extra: serde_json::Value| {
            let mut block = serde_json::json!({
                "enabled": true, "b2_bucket": "fixture", "b2_path": "",
                "b2_key_id": "fixture-id", "b2_app_key": "fixture-key",
            });
            for (key, value) in extra.as_object().expect("an object") {
                block[key] = value.clone();
            }
            block
        };
        let legacy = block(serde_json::json!({}));
        assert!(
            awaiting_block(Some(&legacy), state.path()),
            "bound at start"
        );
        let bound = block(serde_json::json!({"protocol": 2}));
        assert!(awaiting_block(Some(&bound), state.path()), "bound");
        let pinned = block(serde_json::json!({"protocol": 1}));
        assert!(!awaiting_block(Some(&pinned), state.path()), "pinned");
        assert!(!awaiting_block(None, state.path()), "no sync block");
    }
}
