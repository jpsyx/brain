//! Plan unit M5.6, design D10 and 4.12: nothing in Brain takes, tests or
//! waits on a sync lock. A text scan of `src/`.
//!
//! The v2 runner's election lock belongs to `src/sync/` alone. The legacy
//! workspace sync lock is still named by the call sites below, which ask
//! `sync::v2::quiet` first and take it only for a legacy workspace. M8
//! deletes the legacy engine and empties the list.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Files outside `src/sync/` that still name the legacy sync lock or its
/// receive journal, as of plan unit M5.6.
const LEGACY_CALL_SITES: &[&str] = &[
    "src/agent/generation_tests.rs",
    "src/command/sync.rs",
    "src/migration/mod.rs",
    "src/share/workflow.rs",
    "src/share/workflow_tests.rs",
    "src/skills/generation.rs",
    "src/skills/install.rs",
    "src/skills/install_transaction/identity.rs",
    "src/skills/install_transaction/identity/tests.rs",
    "src/skills/reconcile.rs",
    "src/skills/reconcile/current.rs",
    "src/skills/reconcile/lock.rs",
    "src/skills/transaction_boundary_tests.rs",
    "src/startup_migration/receive.rs",
    "src/startup_migration/skill_refresh.rs",
    "src/startup_migration/skill_refresh/recovery.rs",
    "src/startup_migration/task_deletion_skills.rs",
    "src/tui/app_brain/tests/skill_session/configured.rs",
    "src/tui/app_skill_session/lifecycle.rs",
];

const RUNNER_LOCK: &[&str] = &[
    "runner.lock",
    "RunnerLock",
    "runner::election",
    "election::try_lock",
];

const LEGACY_LOCK: &[&str] = &[
    "sync::lock::",
    "acquire_sync",
    "sync_active(",
    "receive_phase(",
];

/// Every `.rs` file under `src/` outside `src/sync/`, relative to the
/// crate root, with its text.
fn sources_outside_sync() -> Vec<(String, String)> {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source_root = crate_root.join("src");
    let mut files = Vec::new();
    for entry in walkdir::WalkDir::new(&source_root) {
        let entry = entry.expect("walk production source");
        let path = entry.path();
        if !entry.file_type().is_file()
            || path.extension().and_then(|extension| extension.to_str()) != Some("rs")
            || path.starts_with(source_root.join("sync"))
        {
            continue;
        }
        let relative: PathBuf = path
            .strip_prefix(crate_root)
            .expect("under the crate")
            .to_path_buf();
        let text = std::fs::read_to_string(path).expect("read production source");
        files.push((relative.to_string_lossy().into_owned(), text));
    }
    assert!(!files.is_empty(), "no sources found under src/");
    files
}

#[test]
fn nothing_outside_sync_names_the_runner_lock() {
    for (path, text) in sources_outside_sync() {
        for name in RUNNER_LOCK {
            assert!(!text.contains(name), "{path} names {name}");
        }
    }
}

#[test]
fn only_the_listed_legacy_call_sites_name_the_sync_lock() {
    let found: BTreeSet<String> = sources_outside_sync()
        .into_iter()
        .filter(|(_, text)| LEGACY_LOCK.iter().any(|name| text.contains(name)))
        .map(|(path, _)| path)
        .collect();
    let listed: BTreeSet<String> = LEGACY_CALL_SITES
        .iter()
        .map(|path| (*path).to_owned())
        .collect();
    let unlisted: Vec<&String> = found.difference(&listed).collect();
    let stale: Vec<&String> = listed.difference(&found).collect();
    assert!(
        unlisted.is_empty(),
        "new code names the legacy sync lock; ask sync::v2::quiet instead: {unlisted:?}"
    );
    assert!(
        stale.is_empty(),
        "these no longer name the legacy sync lock; remove them from the list: {stale:?}"
    );
}
