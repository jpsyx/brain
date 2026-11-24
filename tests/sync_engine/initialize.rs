//! First-run initialization of an empty root bound to the new engine (M5
//! review): nothing seeding writes is written before the ledger's first
//! contact (C16), so a joining Mac takes the remote's files rather than
//! Brain's defaults, which a later capture would publish as newer.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use brain_sync::client::Phase;

use super::support::{WORKSPACE, World, assert_success, status, stderr, write};

const LOOKUP: &[u8] =
    b"name,namespace,title,status,priority,due,directory\nhome,personal,Home,active,p2,,projects/home\n";
/// Files only first-run seeding writes into an empty root. The remote holds
/// the first.
const SEEDED: [&str; 2] = [
    "projects/projects-lookup.csv",
    "resources/zotero-lookup.csv",
];

/// An `rclone` whose daemon (`rclone rcd`) stands still for 6 s, under the
/// daemon's 10 s start limit, before it runs; direct calls run at once.
fn slow_daemon(dir: &Path, real: &Path) -> PathBuf {
    let script = dir.join("slow-daemon-rclone");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nif [ \"$1\" = rcd ]; then\n  sleep 6\nfi\nexec '{real}' \"$@\"\n",
            real = real.display(),
        ),
    )
    .expect("the slow rclone");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("an executable script");
    script
}

fn holds(root: &Path, path: &str, bytes: &[u8]) -> bool {
    std::fs::read(root.join(path)).is_ok_and(|found| found == bytes)
}

#[test]
fn a_joining_empty_root_is_not_seeded_before_first_contact() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    write(&a, "projects/projects-lookup.csv", LOOKUP);
    assert_success(&world.brain(&a, &["-w", WORKSPACE, "sync"]), "a publishes");
    let b = world.mac("b");
    std::fs::remove_dir_all(b.root.join("tasks")).expect("an empty root on b");
    let real = brain_sync::remote::daemon::find_rclone().expect("rclone");
    let slow = slow_daemon(&b.home, &real);
    let slow = slow.to_str().expect("a UTF-8 path");

    let output = world.brain_with(
        &b,
        &[("REAL_RCLONE", slow)],
        &["-w", WORKSPACE, "tasks", "today", "--no-tui"],
    );

    assert_success(&output, "the first command on b");
    let text = stderr(&output);
    assert!(!text.contains("finishing its configured sync"), "{text}");
    assert!(text.contains("Joining family from its sync"), "{text}");
    assert_eq!(status(&b).last_check_ms, None, "b reached the remote early");
    for path in SEEDED {
        assert!(
            !b.root.join(path).exists(),
            "{path} was seeded before first contact: {:?}",
            std::fs::read_to_string(b.root.join(path)),
        );
    }

    world.wait_until("a's lookup reaches b and b's runner is idle", || {
        holds(&b.root, "projects/projects-lookup.csv", LOOKUP) && status(&b).phase == Phase::Idle
    });
    let output = world.brain(&b, &["-w", WORKSPACE, "tasks", "today", "--no-tui"]);
    assert_success(&output, "the next command on b");
    assert!(
        b.root.join("resources/zotero-lookup.csv").is_file(),
        "after first contact, what the remote lacks is seeded"
    );
    assert!(holds(&b.root, "projects/projects-lookup.csv", LOOKUP));
    assert_success(&world.brain(&b, &["-w", WORKSPACE, "sync"]), "b syncs");
    assert_success(&world.brain(&a, &["-w", WORKSPACE, "sync"]), "a syncs");
    let conflicts = brain_sync::client::conflicts(&b.state).expect("b's conflicts");
    assert!(conflicts.conflicts.is_empty(), "{:?}", conflicts.conflicts);
    assert!(holds(&a.root, "projects/projects-lookup.csv", LOOKUP));
}
