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

/// Names of the runner's election lock, as written in a path or a brace
/// import (`brain_sync::runner::{try_lock, owner, LOCK_FILE, RunnerLock}`).
const RUNNER_LOCK_ITEMS: &[&str] = &["try_lock", "owner", "LOCK_FILE", "RunnerLock"];

/// Calls of the legacy lock functions and of the identity's questions.
const LEGACY_LOCK_CALLS: &[&str] = &["acquire_sync", "sync_active(", "receive_phase("];

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Every place `prefix` is followed by a whole item name, and every brace
/// import `prefix{ ... }`, as the item names they reach.
fn items_after(text: &str, prefix: &str) -> Vec<String> {
    let mut items = Vec::new();
    for (at, _) in text.match_indices(prefix) {
        if text[..at].ends_with(is_ident) {
            continue;
        }
        let rest = &text[at + prefix.len()..];
        if let Some(group) = rest.strip_prefix('{') {
            let group = &group[..group.find('}').unwrap_or(group.len())];
            items.extend(
                group
                    .split(|c: char| !is_ident(c))
                    .filter(|item| !item.is_empty())
                    .map(str::to_owned),
            );
        } else {
            let end = rest.find(|c: char| !is_ident(c)).unwrap_or(rest.len());
            items.push(rest[..end].to_owned());
        }
    }
    items
}

/// Whether `text` reaches the runner's election lock.
fn names_runner_lock(text: &str) -> bool {
    text.contains("runner.lock")
        || text.contains("RunnerLock")
        || text.contains("LOCK_FILE")
        || ["runner::", "election::"].iter().any(|prefix| {
            items_after(text, prefix)
                .iter()
                .any(|item| item == "election" || RUNNER_LOCK_ITEMS.contains(&item.as_str()))
        })
}

/// Whether `text` reaches the legacy workspace sync lock: the module itself,
/// in a path or an import (so `lock::try_acquire(` after `use
/// crate::sync::lock;` counts), or the identity's sync questions.
fn names_legacy_lock(text: &str) -> bool {
    LEGACY_LOCK_CALLS.iter().any(|call| text.contains(call))
        || items_after(text, "sync::")
            .iter()
            .any(|item| item == "lock")
}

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
        assert!(!names_runner_lock(&text), "{path} names the runner lock");
    }
}

#[test]
fn only_the_listed_legacy_call_sites_name_the_sync_lock() {
    let found: BTreeSet<String> = sources_outside_sync()
        .into_iter()
        .filter(|(_, text)| names_legacy_lock(text))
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

#[test]
fn the_runner_lock_matcher_catches_every_way_to_reach_it() {
    for text in [
        "use brain_sync::runner::{self, RunnerLock};",
        "let lock = brain_sync::runner::try_lock(dir, v)?;",
        "use brain_sync::runner::{owner, RunnerInfo};",
        "use brain_sync::runner::{\n    LOCK_FILE,\n};",
        "use brain_sync::runner;\nrunner::try_lock(dir, v)",
        "if runner::owner(dir)?.is_some() {}",
        "dir.join(\"runner.lock\")",
    ] {
        assert!(names_runner_lock(text), "{text}");
    }
    for text in [
        "use brain_sync::runner::RunnerInfo;",
        "use brain_sync::runner::{PassCounts, RunnerInfo};",
        "let owner = record.owner();",
    ] {
        assert!(!names_runner_lock(text), "{text}");
    }
}

#[test]
fn the_legacy_lock_matcher_catches_an_imported_module() {
    for text in [
        "crate::sync::lock::try_acquire(&path)",
        "use crate::sync::lock;\nlock::try_acquire(&path)",
        "use crate::sync::lock as legacy;",
        "use crate::sync::{config::SyncConfig, lock};\nlock::is_active(&path)",
        "use crate::sync::{\n    lock,\n    journal::Journal,\n};",
        "identity.acquire_sync()?",
        "identity.receive_phase()?",
    ] {
        assert!(names_legacy_lock(text), "{text}");
    }
    for text in [
        "use crate::sync::lockstep;",
        "use crate::sync::{config::SyncConfig, journal};",
        "super::lock::acquire(identity)",
        "crate::workspace::registry::lock::try_acquire(&path)",
    ] {
        assert!(!names_legacy_lock(text), "{text}");
    }
}
