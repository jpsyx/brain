//! System tests of the v2 sync engine through the real binary (plan
//! milestone M5). Each skips when `rclone` is not installed.

#[path = "sync_engine/support.rs"]
mod support;

#[path = "sync_engine/b2.rs"]
mod b2;

#[path = "sync_engine/commands.rs"]
mod commands;

#[path = "sync_engine/conflicts.rs"]
mod conflicts;

#[path = "sync_engine/crash.rs"]
mod crash;

#[path = "sync_engine/follow.rs"]
mod follow;

#[path = "sync_engine/fresh_join.rs"]
mod fresh_join;

#[path = "sync_engine/fresh_join_startup.rs"]
mod fresh_join_startup;

#[path = "sync_engine/held.rs"]
mod held;

#[path = "sync_engine/initialize.rs"]
mod initialize;

#[path = "sync_engine/join.rs"]
mod join;

#[path = "sync_engine/legacy.rs"]
mod legacy;

#[path = "sync_engine/load.rs"]
mod load;

#[path = "sync_engine/migration.rs"]
mod migration;

#[path = "sync_engine/never_blocks.rs"]
mod never_blocks;

#[path = "sync_engine/protect.rs"]
mod protect;

#[path = "sync_engine/r_cases.rs"]
mod r_cases;

#[path = "sync_engine/receiver.rs"]
mod receiver;

#[path = "sync_engine/rehearsal.rs"]
mod rehearsal;

#[path = "sync_engine/registry.rs"]
mod registry;

#[path = "sync_engine/rollback.rs"]
mod rollback;

#[path = "sync_engine/rollback_repeat.rs"]
mod rollback_repeat;

#[path = "sync_engine/setup.rs"]
mod setup;

#[path = "sync_engine/task_hints.rs"]
mod task_hints;

#[path = "sync_engine/tui.rs"]
mod tui;

use support::{WORKSPACE, World, assert_success, has_head, object_path};

const NOTE: &[u8] = b"# Hello\n\nA note that must reach the remote.\n";

#[test]
fn a_v2_workspace_publishes_through_the_runner() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    std::fs::create_dir_all(mac.root.join("notes")).expect("notes");
    std::fs::write(mac.root.join("notes/hello.md"), NOTE).expect("a note");

    let output = world.brain(&mac, &["-w", WORKSPACE, "tasks", "today", "--no-tui"]);
    assert_success(&output, "the task command");

    let store = world.store();
    let object = object_path(&store, NOTE);
    world.wait_until("the remote holds a head and the note's object", || {
        has_head(&store) && object.is_file()
    });
    assert_eq!(std::fs::read(&object).expect("the object"), NOTE);
}

#[test]
fn a_second_runner_exits_silently() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    let output = world.brain(&mac, &["-w", WORKSPACE, "tasks", "today", "--no-tui"]);
    assert_success(&output, "the task command");
    let runner = || {
        brain_sync::client::status(&mac.state)
            .ok()
            .and_then(|status| status.runner)
    };
    world.wait_until("a runner holds the lock", || runner().is_some());
    let first = runner();

    let output = world.brain(&mac, &["-w", WORKSPACE, "sync", "__runner"]);

    assert_success(&output, "the second runner");
    assert!(
        output.stdout.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        output.stderr.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(runner(), first, "the first runner still serves");
}
