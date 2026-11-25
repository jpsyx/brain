//! Migrating a Mac to the new engine (plan milestone M6) through the real
//! binary: the startup binding and the installer's coordination with a live
//! runner (unit M6.1).

use super::support::{WORKSPACE, World, assert_success, remove_sync, status, sync_block};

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
