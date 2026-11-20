//! Task commands hint the task tables to the runner and never wait for it,
//! through the binary (plan unit M5.5).

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use serde_json::Value;

use super::support::{LIVENESS, WORKSPACE, World, assert_success, set_sync};

/// How long the slow `rclone` stands still before it runs. Under the
/// daemon's 10 s start limit, so the runner's first start succeeds.
const SLOW_START_SECONDS: u32 = 6;

/// An `rclone` that, the first time it runs, stands still and then leaves
/// `marker` before it runs the real one.
fn slow_rclone(dir: &Path, real: &Path, marker: &Path) -> std::path::PathBuf {
    let script = dir.join("slow-rclone");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nif [ ! -e '{marker}' ]; then\n  sleep {SLOW_START_SECONDS}\n  touch '{marker}'\nfi\nexec '{real}' \"$@\"\n",
            marker = marker.display(),
            real = real.display(),
        ),
    )
    .expect("the slow rclone");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("an executable script");
    script
}

#[test]
fn a_task_command_returns_while_the_daemon_is_still_starting() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let b = world.mac("b");
    // With the watcher off, only the hint and the runner's own start-up
    // reconcile can find the new task.
    set_sync(&a, "watch", Value::Bool(false));
    for mac in [&a, &b] {
        assert_success(
            &world.brain(mac, &["-w", WORKSPACE, "sync"]),
            "the first sync",
        );
    }
    brain_sync::client::stop_runner(&a.state, LIVENESS).expect("a's runner stops");
    // B's runner stays, polling the remote.
    let _lease = brain_sync::client::hold_open(&b.state).expect("a frontend lease");
    let real = brain_sync::remote::daemon::find_rclone().expect("rclone");
    let marker = a.home.join("rclone-started");
    let slow = slow_rclone(&a.home, &real, &marker);

    let output = world.brain_with(
        &a,
        &[("REAL_RCLONE", slow.to_str().expect("a UTF-8 path"))],
        &[
            "-w",
            WORKSPACE,
            "tasks",
            "add",
            "--name",
            "Water the ferns",
            "--type",
            "personal",
            "--priority",
            "p2",
        ],
    );

    assert_success(&output, "brain tasks add");
    assert!(
        !marker.exists(),
        "the task command waited for the rclone daemon"
    );
    world.wait_until("a's runner reaches the remote", || marker.exists());
    world.wait_until("the task reaches b with no further command", || {
        std::fs::read_to_string(b.root.join("tasks/tasks.csv"))
            .is_ok_and(|text| text.contains("Water the ferns"))
    });
}
