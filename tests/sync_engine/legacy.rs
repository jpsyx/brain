//! A Mac the legacy engine synced (plan unit M6.2): its remote directory
//! mirrors its workspace with equal modification times, beside the legacy
//! workspace manifest an older Brain wrote, and its `sync` block has no
//! `protocol`, so the next command binds it and its first runner runs a
//! genesis. A second such Mac (`legacy_peer`) holds the legacy tree, and
//! its first runner joins the store genesis built (unit M6.3).

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use brain::sync::v2::migrate::report::{self, Report};
use serde_json::Value;

use super::support::{
    Mac, WORKSPACE, WORKSPACE_ID, World, assert_success, listing, remove_sync, set_sync,
};

/// The legacy manifest's key below the legacy root.
pub const MANIFEST: &str = ".config/workspace.json";

/// The world's legacy root: the bucket directory the store lives inside.
pub fn legacy_root(world: &World) -> PathBuf {
    world.remote().join("fixture")
}

/// The legacy manifest an older Brain wrote for the fixture workspace.
pub fn legacy_manifest() -> Vec<u8> {
    format!(
        "{{\n  \"schema_version\": 1,\n  \"workspace_id\": \"{WORKSPACE_ID}\",\n  \"receiver_ingress_id\": \"7a0c1d2e-3f40-4152-8637-48596a7b8c9d\",\n  \"minimum_brain_version\": \"0.108.3\"\n}}\n"
    )
    .into_bytes()
}

/// Makes `mac` a Mac the legacy engine synced, with `files` and one task
/// written first. The task is added with sync switched off, so whatever
/// Brain's start-up writes into the root is in the mirror too. Returns the
/// legacy manifest.
pub fn legacy_synced(world: &World, mac: &Mac, files: &[(&str, &[u8])]) -> Vec<u8> {
    remove_sync(mac, "protocol");
    set_sync(mac, "enabled", Value::Bool(false));
    set_sync(mac, "watch", Value::Bool(false));
    for (path, bytes) in files {
        super::support::write(mac, path, bytes);
    }
    let add = [
        "-w",
        WORKSPACE,
        "tasks",
        "add",
        "--name",
        "Repot the fern",
        "--type",
        "personal",
        "--priority",
        "p2",
    ];
    assert_success(&world.brain(mac, &add), "a task added with sync off");
    let legacy = legacy_root(world);
    mirror(&mac.root, &legacy);
    let manifest = legacy_manifest();
    fs::write(legacy.join(MANIFEST), &manifest).expect("the legacy manifest");
    set_sync(mac, "enabled", Value::Bool(true));
    manifest
}

/// The generated skill directories: each Mac renders its own, and the
/// legacy engine never syncs them.
const SKILL_OUTPUTS: [&str; 4] = [
    ".agents/skills/",
    ".claude/skills/",
    ".codex/skills/",
    ".opencode/skills/",
];

/// Makes `mac` a second Mac the legacy engine synced with the world's
/// legacy tree: its root holds every legacy file the legacy engine syncs,
/// with its modification time, but not the store or the remote workspace
/// manifest, and its legacy CSV baselines hold the legacy task tables. Its
/// `sync` block has no `protocol`, so its next command binds it.
pub fn legacy_peer(world: &World, mac: &Mac) {
    remove_sync(mac, "protocol");
    set_sync(mac, "watch", Value::Bool(false));
    let legacy = legacy_root(world);
    // The legacy engine's three-way merge base, as its last sync left it.
    let baselines = mac
        .state
        .parent()
        .expect("the workspace cache")
        .join("sync/baselines");
    fs::create_dir_all(&baselines).expect("the baseline directory");
    for table in ["tasks.csv", "habits.csv"] {
        fs::copy(legacy.join("tasks").join(table), baselines.join(table))
            .expect("a legacy baseline");
    }
    for path in listing(&legacy) {
        if path.starts_with("brain-sync-v2/")
            || path == MANIFEST
            || SKILL_OUTPUTS.iter().any(|dir| path.starts_with(dir))
        {
            continue;
        }
        copy_with_time(&legacy.join(&path), &mac.root.join(&path));
    }
}

/// Copies every file below `from` to the same path below `to`, with its
/// modification time.
fn mirror(from: &Path, to: &Path) {
    for path in listing(from) {
        copy_with_time(&from.join(&path), &to.join(&path));
    }
}

fn copy_with_time(source: &Path, target: &Path) {
    fs::create_dir_all(target.parent().expect("a parent")).expect("a directory");
    fs::copy(source, target).expect("a mirrored file");
    let modified = fs::metadata(source)
        .and_then(|metadata| metadata.modified())
        .expect("a modification time");
    File::options()
        .write(true)
        .open(target)
        .and_then(|file| file.set_modified(modified))
        .expect("the same modification time");
}

/// `mac`'s migration report, once the runner wrote one.
pub fn migration(mac: &Mac) -> Option<Report> {
    report::read(&mac.state).ok().flatten()
}

/// True once `mac`'s genesis is done.
pub fn genesis_done(mac: &Mac) -> bool {
    migration(mac).is_some_and(|report| report.finished_ms.is_some())
}

/// True once `mac`'s join is done.
pub fn join_done(mac: &Mac) -> bool {
    migration(mac).is_some_and(|report| report.mode == "join" && report.finished_ms.is_some())
}

/// Files that are not synced by design: the workspace manifest and setup
/// claims, the machine-local ID counters and task-store schema (C4), and
/// Brain's own scratch files.
fn synced(path: &str) -> bool {
    !matches!(
        path,
        ".config/workspace.json"
            | "tasks/.tasks_next_id"
            | "tasks/.habits_next_id"
            | "tasks/SCHEMA.json"
    ) && !path.starts_with(".config/workspace-claims/")
        && !path.split('/').any(|part| part.starts_with(".brain-"))
}

/// Every synced file below `root` with its bytes.
pub fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    listing(root)
        .into_iter()
        .filter(|path| synced(path))
        .map(|path| {
            let bytes = fs::read(root.join(&path)).expect("a workspace file");
            (path, bytes)
        })
        .collect()
}
