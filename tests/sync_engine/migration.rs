//! Migrating a Mac to the new engine (plan milestone M6) through the real
//! binary: the startup binding and the installer's coordination with a live
//! runner (unit M6.1), genesis from a legacy-synced bucket (unit M6.2), and
//! the legacy conflict copies it tidies first (unit M6.4). A second Mac
//! joining the store is in `join.rs` (unit M6.3).

use super::crash::{add_task, kill_runner};
use super::legacy::{
    MANIFEST, genesis_done, join_done, legacy_peer, legacy_root, legacy_synced, migration, tree,
};
use super::support::{
    Mac, WORKSPACE, World, assert_success, listing, object_path, remove_sync, status, stdout,
    sync_block, wait_until_or, write,
};

#[test]
fn the_installer_route_stops_a_live_runner() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    assert_success(
        &world.brain(&mac, &["-w", WORKSPACE, "tasks", "today", "--no-tui"]),
        "the task command",
    );
    world.wait_until("a runner holds the lock", || status(&mac).runner.is_some());
    let version = env!("CARGO_PKG_VERSION");

    let output = world.brain(
        &mac,
        &[
            "__migrate",
            "--from-version",
            version,
            "--to-version",
            version,
        ],
    );

    assert_success(&output, "the installer's migration");
    assert!(
        status(&mac).runner.is_none(),
        "no process holds the election lock"
    );
}

#[test]
fn an_ordinary_start_binds_a_legacy_workspace() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    remove_sync(&mac, "protocol");
    assert!(sync_block(&mac).get("protocol").is_none(), "a legacy Mac");

    let output = world.brain(&mac, &["workspace", "list"]);

    assert_success(&output, "an ordinary command");
    let block = sync_block(&mac);
    assert_eq!(block["protocol"], 2);
    assert_eq!(block["v2_path"], "brain-sync-v2");
    assert_eq!(block["exclude"], serde_json::json!(["/brain-sync-v2/**"]));
    assert_eq!(block["debounce_ms"], 200, "other keys are kept");
}

/// Starts `mac`'s runner with a task command and waits until it serves.
fn live_runner(world: &World, mac: &super::support::Mac) {
    assert_success(
        &world.brain(mac, &["-w", WORKSPACE, "tasks", "today", "--no-tui"]),
        "the task command",
    );
    world.wait_until("a runner holds the lock", || status(mac).runner.is_some());
}

#[test]
fn a_downgrade_stops_a_live_runner_and_keeps_its_state() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    live_runner(&world, &mac);

    let output = world.brain(
        &mac,
        &[
            "__migrate",
            "--from-version",
            env!("CARGO_PKG_VERSION"),
            "--to-version",
            "0.111.0",
        ],
    );

    assert_success(&output, "the downgrade");
    assert!(status(&mac).runner.is_none(), "the runner was stopped");
    assert!(mac.state.join("ledger.db").is_file(), "the state is kept");
    let block = sync_block(&mac);
    assert!(block.get("protocol").is_none(), "{block}");
    assert_eq!(block["exclude"], serde_json::json!(["/brain-sync-v2/**"]));
}

#[test]
fn the_skills_refresh_route_stops_a_live_runner_before_its_guard() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    live_runner(&world, &mac);
    let missing = mac.home.join("no-such-target");

    // Without a target digest the route refuses right after its guard.
    let output = world.brain(
        &mac,
        &[
            "__refresh-workspace-skills",
            "--target-binary",
            missing.to_str().expect("a UTF-8 path"),
            "--target-version",
            env!("CARGO_PKG_VERSION"),
            "--phase",
            "apply",
        ],
    );

    let text = super::support::stderr(&output);
    assert!(!text.contains("Brain is active"), "{text}");
    assert!(text.contains("expected target digest"), "{text}");
    assert!(status(&mac).runner.is_none(), "the runner was stopped");
}

pub(super) const NOTES: [(&str, &[u8]); 3] = [
    ("notes/plan.md", b"# Plan\n\nShip the migration.\n"),
    ("notes/ideas.md", b"# Ideas\n\nA garden.\n"),
    ("projects/home/README.md", b"# Home\n"),
];

/// A file large enough that a 32 KiB/s throttle holds its copy for two minutes.
pub(super) fn big_bytes() -> Vec<u8> {
    (0..4 * 1024 * 1024)
        .map(|n: usize| u8::try_from(n % 241).expect("below 241"))
        .collect()
}

/// Queues a sync as `mac`, which starts its runner when none is alive.
pub(super) fn queue_sync(world: &World, mac: &Mac, env: &[(&str, &str)]) {
    assert_success(
        &world.brain_with(mac, env, &["-w", WORKSPACE, "sync", "--if-idle"]),
        "brain sync --if-idle",
    );
}

/// The paths where two trees differ.
pub(super) fn differences(a: &Mac, b: &Mac) -> Vec<String> {
    let (left, right) = (tree(&a.root), tree(&b.root));
    left.keys()
        .chain(right.keys())
        .filter(|path| left.get(*path) != right.get(*path))
        .cloned()
        .collect()
}

/// True while `mac`'s runner copies the big file into the store.
pub(super) fn copying_big(mac: &Mac) -> bool {
    status(mac)
        .transfers
        .iter()
        .any(|transfer| transfer.label == "big.bin" && transfer.total == Some(4 * 1024 * 1024))
}

#[test]
fn genesis_of_a_legacy_synced_mac_uploads_nothing() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    legacy_synced(&world, &a, &NOTES);

    queue_sync(&world, &a, &[]);

    world.wait_until("a's genesis is done", || genesis_done(&a));
    let report = migration(&a).expect("a report");
    assert_eq!(report.mode, "genesis");
    assert_eq!(report.uploaded.files, 0, "{report:?}");
    assert!(
        report.copied_by_hash.files >= NOTES.len() as u64,
        "{report:?}"
    );
    assert_eq!(report.in_store.files, report.files, "{report:?}");
    for (path, bytes) in NOTES {
        assert!(object_path(&world.store(), bytes).is_file(), "{path}");
    }

    let c = world.mac("c");
    std::fs::remove_dir_all(c.root.join("tasks")).expect("an empty root on c");
    assert_success(&world.brain(&c, &["-w", WORKSPACE, "sync"]), "c joins");
    assert_success(
        &world.brain(&c, &["-w", WORKSPACE, "tasks", "today", "--no-tui"]),
        "an ordinary command on c",
    );
    wait_until_or(
        "c holds a's tree",
        || status(&c).phase == brain_sync::client::Phase::Idle && differences(&a, &c).is_empty(),
        || format!("differ at {:?}; c: {:?}", differences(&a, &c), status(&c)),
    );
}

#[test]
fn genesis_saves_and_raises_the_legacy_manifest() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let original = legacy_synced(&world, &a, &NOTES);

    queue_sync(&world, &a, &[]);

    world.wait_until("a's genesis is done", || genesis_done(&a));
    assert_eq!(
        std::fs::read(a.state.join("legacy-manifest.json")).expect("the kept copy"),
        original
    );
    assert_eq!(
        std::fs::read(world.store().join("legacy-manifest.json")).expect("the store's copy"),
        original
    );
    let remote: serde_json::Value = serde_json::from_slice(
        &std::fs::read(legacy_root(&world).join(MANIFEST)).expect("the remote manifest"),
    )
    .expect("JSON");
    assert_eq!(
        remote["minimum_brain_version"],
        brain::startup_migration::SYNC_ENGINE_VERSION
    );
    let legacy: Vec<String> = listing(&legacy_root(&world))
        .into_iter()
        .filter(|path| !path.starts_with("brain-sync-v2/"))
        .collect();
    for (path, bytes) in NOTES {
        assert!(legacy.iter().any(|listed| listed == path), "{path}");
        assert_eq!(
            std::fs::read(legacy_root(&world).join(path)).expect("legacy"),
            bytes
        );
    }
}

#[test]
fn genesis_survives_a_killed_runner() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let big = big_bytes();
    let mut files: Vec<(&str, &[u8])> = NOTES.to_vec();
    files.push(("big.bin", &big));
    legacy_synced(&world, &a, &files);
    queue_sync(&world, &a, &[("RCLONE_BWLIMIT", "32k")]);
    world.wait_until("the big file's copy is under way", || copying_big(&a));

    kill_runner(&world, &a);
    assert!(!genesis_done(&a), "killed half way");
    add_task(&world, &a, "Water the ferns");

    world.wait_until("the store completes", || genesis_done(&a));
    assert_eq!(
        std::fs::read(object_path(&world.store(), &big)).expect("the big object"),
        big
    );
    for (_, bytes) in NOTES {
        assert!(object_path(&world.store(), bytes).is_file());
    }
    let report = migration(&a).expect("a report");
    assert_eq!(report.uploaded.files, 0, "{report:?}");
    assert_eq!(report.in_store.files, report.files, "{report:?}");
}

#[test]
fn status_shows_migration_progress() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let big = big_bytes();
    let mut files: Vec<(&str, &[u8])> = NOTES.to_vec();
    files.push(("big.bin", &big));
    legacy_synced(&world, &a, &files);
    queue_sync(&world, &a, &[("RCLONE_BWLIMIT", "32k")]);
    world.wait_until("the big file's copy is under way", || copying_big(&a));

    let running = world.brain(&a, &["-w", WORKSPACE, "sync", "status"]);

    assert_success(&running, "the status while genesis runs");
    let text = stdout(&running);
    assert!(text.contains("Migration"), "{text}");
    assert!(text.contains("building the new store"), "{text}");

    brain_sync::client::stop_runner(&a.state, super::support::LIVENESS).expect("the runner stops");
    queue_sync(&world, &a, &[]);
    world.wait_until("a's genesis is done", || genesis_done(&a));
    let done = world.brain(&a, &["-w", WORKSPACE, "sync", "status"]);
    assert_success(&done, "the status after genesis");
    let text = stdout(&done);
    assert!(text.contains("store built"), "{text}");
    assert!(text.contains("0 uploaded"), "{text}");
}

/// The legacy remote manifest's minimum Brain version.
fn remote_minimum(world: &World) -> String {
    std::fs::read(legacy_root(world).join(MANIFEST))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|manifest| {
            manifest["minimum_brain_version"]
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

#[test]
fn upgrading_again_after_a_downgrade_raises_the_manifest_again() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let original = legacy_synced(&world, &a, &NOTES);
    queue_sync(&world, &a, &[]);
    world.wait_until("a's genesis is done", || genesis_done(&a));

    let version = env!("CARGO_PKG_VERSION");
    let down = [
        "__migrate",
        "--from-version",
        version,
        "--to-version",
        "0.111.0",
    ];
    assert_success(&world.brain(&a, &down), "the downgrade");
    assert_eq!(
        std::fs::read(legacy_root(&world).join(MANIFEST)).expect("the remote manifest"),
        original,
        "the downgrade put the original back"
    );
    assert!(sync_block(&a).get("protocol").is_none(), "unbound");

    queue_sync(&world, &a, &[]);

    assert_eq!(sync_block(&a)["protocol"], 2, "bound again");
    world.wait_until("the legacy manifest is raised again", || {
        remote_minimum(&world) == brain::startup_migration::SYNC_ENGINE_VERSION
    });
}

#[test]
fn differing_copies_reach_the_other_mac_as_files() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    legacy_synced(&world, &a, &NOTES);
    // Copies the legacy engine kept on A alone: it never synced them.
    let identical = "notes/plan (conflict mac-b 2026-10-01).md";
    let differing = "notes/ideas (conflict mac-b 2026-10-02).md";
    let orphan = "notes/old.md.__brainconflict__1";
    write(&a, identical, NOTES[0].1);
    write(&a, differing, b"# Ideas\n\nAn orchard.\n");
    write(&a, orphan, b"An old note.\n");

    queue_sync(&world, &a, &[]);
    world.wait_until("a's genesis is done", || genesis_done(&a));

    assert!(
        !a.root.join(identical).exists(),
        "the identical copy is removed"
    );
    let tidied = migration(&a)
        .and_then(|report| report.legacy_copies)
        .expect("the cleanup is in the report");
    assert_eq!(tidied.removed, 1, "{tidied:?}");
    assert_eq!(
        tidied.kept.keys().map(String::as_str).collect::<Vec<_>>(),
        [differing, orphan]
    );
    let shown = world.brain(&a, &["-w", WORKSPACE, "sync", "status"]);
    assert_success(&shown, "brain sync status");
    let text = stdout(&shown);
    assert!(
        text.contains("legacy conflict copies: 1 removed as identical, 2 kept as files"),
        "{text}"
    );
    assert!(!text.contains(differing), "counts only: {text}");

    let b = world.mac("b");
    legacy_peer(&world, &b);
    assert_success(&world.brain(&b, &["-w", WORKSPACE, "sync"]), "b joins");
    world.wait_until("b's join is done", || join_done(&b));

    assert_eq!(
        std::fs::read(b.root.join(differing)).expect("the differing copy on b"),
        b"# Ideas\n\nAn orchard.\n"
    );
    assert_eq!(
        std::fs::read(b.root.join(orphan)).expect("the orphan copy on b"),
        b"An old note.\n"
    );
    assert!(!b.root.join(identical).exists());
    wait_until_or(
        "both trees are equal",
        || differences(&a, &b).is_empty(),
        || format!("{:?}", differences(&a, &b)),
    );
}
