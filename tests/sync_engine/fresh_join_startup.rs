//! What a new Mac's start-up writes into its empty root before its first
//! contact with the store (plan unit M6.7d), as the rehearsal's third Mac
//! does: a root holding only the workspace manifest, and a registry whose
//! `sync` block an older Brain wrote, which this binary binds at start.
//!
//! A portable file Brain writes there before the join has seen the store is
//! a first sight that differs from the store's version, dated now: it wins
//! on every Mac and the other Mac's version becomes a conflict loser. So the
//! managed `AGENTS.md` waits for contact on an empty root (M5 backlog, M6
//! review), including in the start-up writers that run before this binary
//! binds the block. The agent lifecycle files do not wait yet: an open
//! decision, captured by the ignored test below.

use super::fresh_join::{by_content, genesis_with, synced, tasks};
use super::legacy::{join_done, migration};
use super::support::{Mac, WORKSPACE, World, assert_success, status, wait_until_or};

const AGENTS: &str = "AGENTS.md";

/// A workspace-wide skill extension, which `AGENTS.md` renders as a
/// customization section.
const WORKSPACE_EXTENSION: &str = ".config/extensions/workspace.md";

const SETTINGS: &str = ".claude/settings.json";

/// The owner's own Claude settings in the workspace, before Brain merged
/// its hooks into them.
const OWNER_SETTINGS: &str =
    "{\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls)\"\n    ]\n  }\n}\n";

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

/// M6.7d, open: every start writes the agent lifecycle files
/// (`.brain/hooks/*`, `.claude/brain-hooks/*`, `.claude/settings.json`,
/// `.codex/hooks.json`, `.opencode/plugins/brain.js`), which the engine
/// syncs, before first contact too. When the genesis Mac's copy holds the
/// owner's own settings beside Brain's hooks, the new Mac's fresh copy wins
/// and the owner's settings become a conflict loser on every Mac.
#[test]
#[ignore = "known (M6.7d): lifecycle files written before first contact win a join; open decision"]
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
