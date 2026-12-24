//! What a new Mac's start-up writes into its empty root before its first
//! contact with the store (plan unit M6.7d, owner decision E1), as the
//! rehearsal's third Mac does: a root holding only the workspace manifest,
//! and a registry whose `sync` block an older Brain wrote, which this
//! binary binds at start.
//!
//! A portable file Brain writes there before the join has seen the store is
//! a first sight that differs from the store's version, dated now: it wins
//! on every Mac and the other Mac's version becomes a conflict loser. So
//! both the managed `AGENTS.md` (M5 backlog, M6 review) and the agent
//! lifecycle files (E1) wait for first contact, including in the start-up
//! writers that run before this binary binds the block, and regenerate only
//! what is missing afterward.

use super::fresh_join::{by_content, genesis_with, synced, tasks};
use super::initialize::slow_daemon;
use super::legacy::{join_done, migration};
use super::support::{
    Mac, WORKSPACE, World, assert_success, set_sync, status, wait_until_or, write,
};
use super::tui::{Stub, Tui};

const AGENTS: &str = "AGENTS.md";

/// A workspace-wide skill extension, which `AGENTS.md` renders as a
/// customization section.
const WORKSPACE_EXTENSION: &str = ".config/extensions/workspace.md";

const SETTINGS: &str = ".claude/settings.json";
const CODEX_HOOKS: &str = ".codex/hooks.json";

/// Every agent lifecycle file Brain writes into a workspace root.
const LIFECYCLE_FILES: [&str; 11] = [
    ".claude/settings.json",
    ".claude/brain-hooks/claude_session_start_hook.py",
    ".claude/brain-hooks/agent_session_start_hook.py",
    ".claude/brain-hooks/claude_stop_hook.py",
    ".claude/brain-hooks/agent_turn_complete_hook.py",
    ".codex/hooks.json",
    ".brain/hooks/agent_session_start_hook.py",
    ".brain/hooks/agent_session_stop_hook.py",
    ".brain/hooks/receiver_observation_bridge.py",
    ".brain/hooks/pi_brain_extension.ts",
    ".brain/hooks/opencode_brain_plugin.js",
];

/// The owner's own Claude settings in the workspace, before Brain merged
/// its hooks into them.
const OWNER_SETTINGS: &str =
    "{\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls)\"\n    ]\n  }\n}\n";

/// Owner-customized Codex hooks already containing Brain's hooks alongside
/// an owner-specific key.
const OWNER_CODEX_HOOKS: &str = "{\n  \"hooks\": {\n    \"PostToolUse\": [\n      {\n        \"hooks\": [\n          {\n            \"command\": \"test -z \\\"${BRAIN_ROOT-}\\\" || python3 \\\"${BRAIN_LIFECYCLE_DIR-${BRAIN_ROOT}/.brain/hooks}/receiver_observation_bridge.py\\\"\",\n            \"type\": \"command\"\n          }\n        ]\n      }\n    ],\n    \"SessionStart\": [\n      {\n        \"hooks\": [\n          {\n            \"command\": \"test -z \\\"${BRAIN_ROOT-}\\\" || python3 \\\"${BRAIN_LIFECYCLE_DIR-${BRAIN_ROOT}/.brain/hooks}/agent_session_start_hook.py\\\"\",\n            \"type\": \"command\"\n          }\n        ]\n      }\n    ],\n    \"Stop\": [\n      {\n        \"hooks\": [\n          {\n            \"command\": \"test -z \\\"${BRAIN_ROOT-}\\\" || python3 \\\"${BRAIN_LIFECYCLE_DIR-${BRAIN_ROOT}/.brain/hooks}/agent_session_stop_hook.py\\\"\",\n            \"type\": \"command\"\n          }\n        ]\n      }\n    ],\n    \"UserPromptSubmit\": [\n      {\n        \"hooks\": [\n          {\n            \"command\": \"test -z \\\"${BRAIN_ROOT-}\\\" || python3 \\\"${BRAIN_LIFECYCLE_DIR-${BRAIN_ROOT}/.brain/hooks}/receiver_observation_bridge.py\\\"\",\n            \"type\": \"command\"\n          }\n        ]\n      }\n    ]\n  },\n  \"model\": \"owner-model\"\n}\n";

/// A Mac whose root holds only the workspace manifest and whose `sync`
/// block an older Brain wrote, as the rehearsal's new Mac starts.
fn unbound_empty(world: &World, name: &str) -> Mac {
    let mac = world.legacy_mac(name);
    for entry in std::fs::read_dir(&mac.root).expect("the root") {
        let path = entry.expect("an entry").path();
        if path.ends_with(".config") {
            continue;
        }
        if path.is_dir() {
            std::fs::remove_dir_all(&path).expect("remove a directory");
        } else {
            std::fs::remove_file(&path).expect("remove a file");
        }
    }
    for entry in std::fs::read_dir(mac.root.join(".config")).expect(".config") {
        let path = entry.expect("an entry").path();
        if !path.ends_with("workspace.json") {
            std::fs::remove_file(&path).expect("remove a file");
        }
    }
    mac
}

/// Runs a task command on `mac`, its first, which binds it.
fn first_command(world: &World, mac: &Mac) {
    assert_success(
        &world.brain(mac, &["-w", WORKSPACE, "tasks", "today", "--no-tui"]),
        "an ordinary command on the new Mac",
    );
}

/// `mac` joins and settles.
fn join(world: &World, mac: &Mac) {
    assert_success(&world.brain(mac, &["-w", WORKSPACE, "sync"]), "the join");
    wait_until_or(
        "the join is done and the new Mac is idle",
        || {
            join_done(mac) && {
                let now = status(mac);
                now.phase == brain_sync::client::Phase::Idle
                    && now.outbox == 0
                    && now.transfers.is_empty()
            }
        },
        || format!("{:?}", status(mac)),
    );
}

/// M6.7d (b): the skill refresh among the start-up migrations runs before
/// the one that binds the block, so it saw a legacy workspace, published
/// `AGENTS.md` into the empty root, and the join kept that version, which
/// lacked the workspace's customizations, over the store's.
#[test]
fn a_new_mac_writes_no_instructions_before_it_has_seen_the_store() {
    let Some(world) = World::new() else { return };
    let a = genesis_with(
        &world,
        &[(WORKSPACE_EXTENSION, "Prefer metric units.\n")],
        &tasks(),
    );
    let c = unbound_empty(&world, "c");

    first_command(&world, &c);

    assert!(
        !c.root.join(AGENTS).exists(),
        "no AGENTS.md before the join has seen the store"
    );
    join(&world, &c);
    let joined = migration(&c).and_then(|report| report.join);
    assert!(
        joined
            .as_ref()
            .is_some_and(|joined| joined.differing.is_empty()),
        "the join noted no path as differing: {joined:?}"
    );
    assert_eq!(
        std::fs::read(c.root.join(AGENTS)).ok(),
        std::fs::read(a.root.join(AGENTS)).ok(),
        "C holds A's instructions"
    );
}

/// Owner decision E1: agent lifecycle files wait for first contact, so when
/// the genesis Mac's `.claude/settings.json` holds the owner's own entries
/// beside Brain's hooks, the new Mac keeps the store's copy with no
/// differing path and no conflict.
#[test]
fn a_new_mac_keeps_the_owners_settings_beside_brains_hooks() {
    let Some(world) = World::new() else { return };
    let a = genesis_with(&world, &[(SETTINGS, OWNER_SETTINGS)], &tasks());
    let c = unbound_empty(&world, "c");

    first_command(&world, &c);
    join(&world, &c);

    let joined = migration(&c).and_then(|report| report.join);
    let differences = by_content(&synced(&a), &synced(&c));
    assert!(
        differences.equal_in_content(),
        "C differs from A in content: {differences:?}; C's join: {joined:?}"
    );
    assert!(
        joined.is_some_and(|joined| joined.differing.is_empty()),
        "C's join noted no path as differing"
    );
}

#[test]
fn a_new_mac_writes_no_lifecycle_files_before_first_contact() {
    let Some(world) = World::new() else { return };
    let _a = genesis_with(&world, &[(SETTINGS, OWNER_SETTINGS)], &tasks());
    let c = unbound_empty(&world, "c");
    let real = brain_sync::remote::daemon::find_rclone().expect("rclone");
    let slow = slow_daemon(&c.home, &real);
    let slow = slow.to_str().expect("a UTF-8 path");

    let output = world.brain_with(
        &c,
        &[("REAL_RCLONE", slow)],
        &["-w", WORKSPACE, "tasks", "today", "--no-tui"],
    );

    assert_success(&output, "first command before contact");
    assert_eq!(status(&c).last_check_ms, None, "c reached the remote early");
    for path in LIFECYCLE_FILES {
        assert!(
            !c.root.join(path).exists(),
            "{path} was written before first contact"
        );
    }
}

#[test]
fn opening_the_tui_on_a_joining_mac_writes_no_lifecycle_files_before_first_contact() {
    let Some(world) = World::new() else { return };
    let _a = genesis_with(&world, &[(SETTINGS, OWNER_SETTINGS)], &tasks());
    let c = world.mac("c");
    std::fs::remove_dir_all(c.root.join("tasks")).expect("an empty root on c");
    let stub = Stub::install(&c);
    let real = brain_sync::remote::daemon::find_rclone().expect("rclone");
    let slow = slow_daemon(&c.home, &real);
    let slow = slow.to_str().expect("a UTF-8 path");

    let tui = Tui::open_with(&world, &c, &[("REAL_RCLONE", slow)], &[]);
    wait_until_or(
        "the stub agent starts",
        || !stub.starts().is_empty(),
        || tui.screen(),
    );

    assert_eq!(status(&c).last_check_ms, None, "c reached the remote early");
    for path in LIFECYCLE_FILES {
        assert!(
            !c.root.join(path).exists(),
            "{path} was written by TUI startup before first contact"
        );
    }
    tui.quit();
}

#[test]
fn missing_lifecycle_files_are_regenerated_after_contact_while_store_copies_survive() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    set_sync(&a, "watch", serde_json::Value::Bool(false));
    let owner_claude = "{\n  \"hooks\": {\n    \"PostToolUse\": [\n      {\n        \"hooks\": [\n          {\n            \"command\": \"test -z \\\"${BRAIN_ROOT-}\\\" || python3 \\\"${BRAIN_LIFECYCLE_DIR-${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks}/receiver_observation_bridge.py\\\"\",\n            \"type\": \"command\"\n          }\n        ]\n      }\n    ],\n    \"SessionStart\": [\n      {\n        \"hooks\": [\n          {\n            \"command\": \"test -z \\\"${BRAIN_ROOT-}\\\" || python3 \\\"${BRAIN_LIFECYCLE_DIR-${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks}/agent_session_start_hook.py\\\"\",\n            \"type\": \"command\"\n          }\n        ]\n      }\n    ],\n    \"Stop\": [\n      {\n        \"hooks\": [\n          {\n            \"command\": \"test -z \\\"${BRAIN_ROOT-}\\\" || python3 \\\"${BRAIN_LIFECYCLE_DIR-${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks}/agent_session_stop_hook.py\\\"\",\n            \"type\": \"command\"\n          }\n        ]\n      }\n    ],\n    \"UserPromptSubmit\": [\n      {\n        \"hooks\": [\n          {\n            \"command\": \"test -z \\\"${BRAIN_ROOT-}\\\" || python3 \\\"${BRAIN_LIFECYCLE_DIR-${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks}/receiver_observation_bridge.py\\\"\",\n            \"type\": \"command\"\n          }\n        ]\n      }\n    ]\n  },\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls)\"\n    ]\n  }\n}\n";
    write(
        &a,
        ".config/config.json",
        b"{\n  \"access_mode\": \"unrestricted\"\n}\n",
    );
    write(&a, SETTINGS, owner_claude.as_bytes());
    write(&a, CODEX_HOOKS, OWNER_CODEX_HOOKS.as_bytes());
    assert_success(
        &world.brain(&a, &["-w", WORKSPACE, "sync"]),
        "a seeds store",
    );

    let c = unbound_empty(&world, "c");
    let real = brain_sync::remote::daemon::find_rclone().expect("rclone");
    let slow = slow_daemon(&c.home, &real);
    let slow = slow.to_str().expect("a UTF-8 path");
    assert_success(
        &world.brain_with(
            &c,
            &[("REAL_RCLONE", slow)],
            &["-w", WORKSPACE, "tasks", "today", "--no-tui"],
        ),
        "first command on c",
    );
    for path in LIFECYCLE_FILES {
        assert!(
            !c.root.join(path).exists(),
            "{path} existed before first contact"
        );
    }

    join(&world, &c);

    let joined = migration(&c).and_then(|report| report.join);
    assert!(
        joined
            .as_ref()
            .is_some_and(|joined| joined.differing.is_empty()),
        "C's join noted differing paths: {joined:?}"
    );
    assert_eq!(
        std::fs::read_to_string(c.root.join(SETTINGS)).expect("c's claude settings"),
        owner_claude,
        "store's customized .claude/settings.json survived untouched"
    );
    assert_eq!(
        std::fs::read_to_string(c.root.join(CODEX_HOOKS)).expect("c's codex hooks"),
        OWNER_CODEX_HOOKS,
        "store's customized .codex/hooks.json survived untouched"
    );
    for path in LIFECYCLE_FILES {
        assert!(
            c.root.join(path).is_file(),
            "{path} was not regenerated after first contact"
        );
    }

    // A later command and sync keep the customized settings with zero conflicts.
    first_command(&world, &c);
    assert_success(&world.brain(&c, &["-w", WORKSPACE, "sync"]), "c syncs");
    assert_success(&world.brain(&a, &["-w", WORKSPACE, "sync"]), "a syncs");
    for mac in [&a, &c] {
        let conflicts = brain_sync::client::conflicts(&mac.state).expect("conflicts");
        assert!(conflicts.conflicts.is_empty(), "{:?}", conflicts.conflicts);
        assert_eq!(
            std::fs::read_to_string(mac.root.join(SETTINGS)).expect("claude settings"),
            owner_claude
        );
        assert_eq!(
            std::fs::read_to_string(mac.root.join(CODEX_HOOKS)).expect("codex hooks"),
            OWNER_CODEX_HOOKS
        );
    }
}
