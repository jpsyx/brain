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
pub(super) fn slow_daemon(dir: &Path, real: &Path) -> PathBuf {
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

/// The portable files Brain writes into a root on its own: the access mode
/// in the portable config, and the managed instructions.
const PORTABLE: [&str; 2] = [".config/config.json", "AGENTS.md"];

fn config_has_access_mode(root: &Path) -> bool {
    std::fs::read(root.join(".config/config.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|config| config.get("access_mode").is_some())
}

/// The access mode and the managed instructions are portable: written into
/// a joining root before its first contact (C16), each would differ from the
/// remote's copy and the newer would win. A fresh Mac writes them once it
/// made contact; a joining Mac takes the remote's and writes nothing.
#[test]
fn portable_files_wait_for_first_contact_and_a_join_takes_the_remotes() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    assert_success(
        &world.brain(&a, &["-w", WORKSPACE, "sync"]),
        "a's first sync",
    );
    assert_success(&world.brain(&a, &["-w", WORKSPACE, "sync"]), "a publishes");
    assert!(
        config_has_access_mode(&a.root),
        "a fresh Mac gets its access mode"
    );
    assert!(a.root.join("AGENTS.md").is_file(), "and its instructions");
    let mut config: serde_json::Value = serde_json::from_slice(
        &std::fs::read(a.root.join(".config/config.json")).expect("a's config"),
    )
    .expect("JSON");
    config["agenda_dir"] = serde_json::json!("agenda");
    write(
        &a,
        ".config/config.json",
        &serde_json::to_vec_pretty(&config).expect("JSON"),
    );
    assert_success(
        &world.brain(&a, &["-w", WORKSPACE, "sync"]),
        "a publishes its config",
    );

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
    assert_eq!(status(&b).last_check_ms, None, "b reached the remote early");
    assert!(
        !config_has_access_mode(&b.root),
        "b wrote its access mode before contact"
    );
    assert!(
        !b.root.join("AGENTS.md").exists(),
        "b wrote AGENTS.md before contact"
    );

    world.wait_until("b's join is done", || {
        super::legacy::join_done(&b) && status(&b).phase == Phase::Idle
    });
    assert_success(
        &world.brain(&b, &["-w", WORKSPACE, "tasks", "today", "--no-tui"]),
        "a later command on b",
    );
    assert_success(&world.brain(&b, &["-w", WORKSPACE, "sync"]), "b syncs");
    assert_success(&world.brain(&a, &["-w", WORKSPACE, "sync"]), "a syncs");
    for path in PORTABLE {
        let theirs = std::fs::read(a.root.join(path)).expect("a's file");
        assert!(
            holds(&b.root, path, &theirs),
            "{path} differs between the Macs:\na:\n{}\nb:\n{}",
            String::from_utf8_lossy(&theirs),
            std::fs::read_to_string(b.root.join(path)).unwrap_or_default()
        );
    }
    let config = std::fs::read_to_string(b.root.join(".config/config.json")).expect("b's config");
    assert!(
        config.contains("\"agenda_dir\": \"agenda\""),
        "a's setting is kept: {config}"
    );
    let joined = super::legacy::migration(&b)
        .and_then(|report| report.join)
        .expect("a join report");
    assert!(joined.differing.is_empty(), "{joined:?}");
    let conflicts = brain_sync::client::conflicts(&b.state).expect("b's conflicts");
    assert!(conflicts.conflicts.is_empty(), "{:?}", conflicts.conflicts);
    let theirs = brain_sync::client::conflicts(&a.state).expect("a's conflicts");
    assert!(theirs.conflicts.is_empty(), "{:?}", theirs.conflicts);
}
