//! `brain sync setup` under the new engine (plan unit M5.9): setup binds
//! the workspace to protocol 2, then creates the store in an empty remote or
//! joins an existing one through the runner.

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::process::Output;

use brain::workspace::{WorkspaceId, WorkspacePaths};

use super::support::{
    Mac, WORKSPACE, WORKSPACE_ID, World, assert_success, listing, object_path, set_sync, status,
    stderr, sync_block, write,
};

const OTHER_WORKSPACE_ID: &str = "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b";
const NOTE: &[u8] = b"# Plan\n\nA note both Macs start with.\n";

/// The setup command line with every value as a flag.
fn setup_args<'a>(extra: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec![
        "-w",
        WORKSPACE,
        "sync",
        "setup",
        "--b2-bucket",
        "fixture",
        "--b2-key-id",
        "fixture-id",
        "--b2-app-key",
        "fixture-key",
    ];
    args.extend_from_slice(extra);
    args
}

/// Runs setup as `mac`. On a remote without a workspace manifest the first
/// run only stages this workspace's ownership claim and asks to be run
/// again, so a competing setup can stage its own (the identity stages are
/// kept as they were); the second run elects the claim and goes on.
pub fn setup(world: &World, mac: &Mac, extra: &[&str]) -> Output {
    let first = world.brain(mac, &setup_args(extra));
    if stderr(&first).contains("ownership claim staged") {
        return world.brain(mac, &setup_args(extra));
    }
    first
}

/// Pins `mac` to the legacy engine. From 0.112.0 the startup migration binds
/// a block with no `protocol` key, so `1` is what a legacy Mac looks like to
/// setup.
fn legacy(mac: &Mac) {
    set_sync(mac, "protocol", serde_json::json!(1));
}

/// Creates the fixture's bucket: a real bucket exists before setup runs.
pub fn empty_bucket(world: &World) {
    std::fs::create_dir_all(world.remote().join("fixture")).expect("the bucket");
}

/// Each file under `root` with its inode: an install replaces the inode.
fn inodes(root: &Path) -> BTreeMap<String, u64> {
    listing(root)
        .into_iter()
        .map(|path| {
            let inode = std::fs::metadata(root.join(&path))
                .expect("a workspace file")
                .ino();
            (path, inode)
        })
        .collect()
}

#[test]
fn setup_on_an_empty_remote_creates_the_store() {
    let Some(world) = World::new() else { return };
    empty_bucket(&world);
    let mac = world.mac("a");
    legacy(&mac);
    write(&mac, "notes/plan.md", NOTE);

    let output = setup(&world, &mac, &[]);

    assert_success(&output, "setup");
    let format = world.store().join("format.json");
    let format: serde_json::Value =
        serde_json::from_slice(&std::fs::read(format).expect("format.json")).expect("JSON");
    assert_eq!(format["workspace"], WORKSPACE_ID);
    let block = sync_block(&mac);
    assert_eq!(block["protocol"], 2);
    assert_eq!(block["v2_path"], "brain-sync-v2");
    assert_eq!(block["debounce_ms"], 200, "setup keeps the tuning keys");
    assert!(
        object_path(&world.store(), NOTE).is_file(),
        "setup returns once the note is published"
    );
}

#[test]
fn setup_on_a_second_mac_joins_with_no_conflicts_and_no_downloads() {
    let Some(world) = World::new() else { return };
    empty_bucket(&world);
    let a = world.mac("a");
    let b = world.mac("b");
    for mac in [&a, &b] {
        legacy(mac);
        write(mac, "notes/plan.md", NOTE);
        write(mac, "projects/home/README.md", b"# Home\n");
    }
    assert_success(&setup(&world, &a, &[]), "setup on a");
    let before = inodes(&b.root);

    let output = setup(&world, &b, &[]);

    assert_success(&output, "setup on b");
    let text = stderr(&output);
    assert!(text.contains("applied 0 files"), "{text}");
    assert!(text.contains("0 conflicts"), "{text}");
    let conflicts = brain_sync::client::conflicts(&b.state).expect("the conflicts");
    assert!(conflicts.conflicts.is_empty(), "{:?}", conflicts.conflicts);
    let after = inodes(&b.root);
    for (path, inode) in &before {
        assert_eq!(after.get(path), Some(inode), "{path} was replaced");
    }
}

#[test]
fn setup_stops_a_live_runner_first() {
    let Some(world) = World::new() else { return };
    empty_bucket(&world);
    let mac = world.mac("a");
    assert_success(
        &world.brain(&mac, &["-w", WORKSPACE, "tasks", "today", "--no-tui"]),
        "the task command",
    );
    world.wait_until("a runner holds the lock", || status(&mac).runner.is_some());
    let first = status(&mac).runner;
    let paths = WorkspacePaths::new(
        &mac.home,
        WorkspaceId::parse(WORKSPACE_ID).expect("the workspace UUID"),
    );
    std::fs::create_dir_all(paths.sync_lock().parent().expect("a parent")).expect("the cache");
    let _legacy = brain::sync::lock::try_acquire(&paths.sync_lock()).expect("the legacy lock");

    // The runner wrote the store before any setup published a manifest.
    let output = setup(&world, &mac, &["--adopt-workspace-id", WORKSPACE_ID]);

    assert_success(&output, "setup while a runner serves");
    let text = stderr(&output);
    assert!(text.contains("Stopping the sync runner"), "{text}");
    assert!(!text.contains("another sync owns"), "{text}");
    assert_ne!(status(&mac).runner, first, "the first runner was stopped");
}

#[test]
fn setup_refuses_a_store_for_another_workspace() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    legacy(&mac);
    std::fs::create_dir_all(world.store()).expect("the store");
    std::fs::write(
        world.store().join("format.json"),
        format!(
            r#"{{"protocol":2,"workspace":"{OTHER_WORKSPACE_ID}","required":[],"created_by":"{OTHER_WORKSPACE_ID}","created_at":1}}"#
        ),
    )
    .expect("another workspace's format.json");

    let output = setup(&world, &mac, &["--adopt-workspace-id", WORKSPACE_ID]);

    assert!(!output.status.success(), "setup must refuse the store");
    let text = stderr(&output);
    assert!(text.contains(OTHER_WORKSPACE_ID), "{text}");
    assert!(text.contains(WORKSPACE_ID), "{text}");
    let block = sync_block(&mac);
    assert_eq!(
        block["protocol"], 1,
        "a refused setup leaves the block as it was"
    );
    assert_eq!(
        block["exclude"],
        serde_json::json!(["/brain-sync-v2/**"]),
        "a legacy sync after a refused setup never downloads the store"
    );
}
