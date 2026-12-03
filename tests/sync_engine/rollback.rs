//! Rolling both Macs back to the legacy engine (plan unit M6.5; design 5,
//! `down`, and the migration criterion of design 1), through the real
//! binary. Two Macs sync with the legacy engine, upgrade (A builds the
//! store, B joins), edit under the new engine and converge, then downgrade
//! through the installer's migration route. The legacy engine resumes where
//! it left off: it takes the new engine's edits as ordinary local changes
//! and never touches the store.
//!
//! The older Brain a downgrade returns to ignores `protocol`, but this
//! binary binds a block without one at startup. Each legacy command
//! therefore pins `protocol = 1`, which the startup migration leaves alone,
//! for its own run only ([`legacy`]).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Output;

use brain::sync::identity::{RemoteIdentityDecision, check_remote_manifest_identity};
use brain::workspace::{ManifestError, WorkspaceId};

use super::crash::add_task;
use super::legacy::{
    MANIFEST, genesis_done, join_done, legacy_manifest, legacy_root, legacy_synced, tree,
};
use super::migration::{NOTES, differences, queue_sync};
use super::support::{
    LIVENESS, Mac, WORKSPACE, WORKSPACE_ID, World, assert_success, listing, object_path,
    remove_sync, set_sync, stderr, stdout, sync_block, wait_until_or, write,
};

/// The newest Brain before the new engine: what a downgrade returns to.
pub(super) const OLD: &str = "0.111.0";
/// This Brain.
pub(super) const NEW: &str = env!("CARGO_PKG_VERSION");

const TASK: &str = "Repot the fern";
/// What each Mac edits under the new engine: A a note and the priority of
/// `TASK`, B another note and a new task.
const A_NOTE: (&str, &[u8]) = (
    "notes/plan.md",
    b"# Plan\n\nA's edit under the new engine.\n",
);
const B_NOTE: (&str, &[u8]) = (
    "notes/ideas.md",
    b"# Ideas\n\nB's edit under the new engine.\n",
);
const B_TASK: &str = "Sweep the porch";

/// What each Mac edits under the legacy engine after the rollback: A a
/// note, B the notes of `B_TASK`.
const A_LEGACY_NOTE: (&str, &[u8]) = ("notes/plan.md", b"# Plan\n\nA's edit after the rollback.\n");
const B_LEGACY_NOTES: &str = "Use the soft broom";

/// Runs `args` as `mac` the way the older Brain would, with `protocol = 1`
/// pinned for the run.
pub(super) fn legacy(world: &World, mac: &Mac, args: &[&str]) -> Output {
    set_sync(mac, "protocol", serde_json::json!(1));
    let output = world.brain(mac, args);
    remove_sync(mac, "protocol");
    output
}

/// One legacy `brain sync` as `mac`, which must end clean.
pub(super) fn legacy_sync(world: &World, mac: &Mac) {
    let output = legacy(world, mac, &["-w", WORKSPACE, "sync"]);
    assert_success(&output, "a legacy sync");
    assert!(
        stdout(&output).contains("sync complete."),
        "a clean legacy sync\nstdout:\n{}\nstderr:\n{}",
        stdout(&output),
        stderr(&output)
    );
}

/// One `brain sync` as `mac` under the new engine.
pub(super) fn sync(world: &World, mac: &Mac) {
    assert_success(&world.brain(mac, &["-w", WORKSPACE, "sync"]), "a sync");
}

/// Every file below `directory` with its bytes.
fn contents(directory: &Path) -> BTreeMap<String, Vec<u8>> {
    listing(directory)
        .into_iter()
        .map(|path| {
            let bytes = std::fs::read(directory.join(&path)).expect("a file");
            (path, bytes)
        })
        .collect()
}

/// The task table's row holding `name`, split into cells.
fn task_cells(root: &Path, name: &str) -> Option<Vec<String>> {
    let table = std::fs::read_to_string(root.join("tasks/tasks.csv")).ok()?;
    table
        .lines()
        .find(|line| line.split(',').any(|cell| cell == name))
        .map(|line| line.split(',').map(str::to_owned).collect())
}

/// Two Macs the legacy engine synced: the remote mirrors A, which wrote
/// `NOTES` and `TASK`, beside the workspace manifest an older Brain wrote;
/// B starts empty. Each runs a legacy sync, and A a second one, so both hold
/// a legacy baseline and equal trees.
pub(super) fn synced_on_legacy(world: &World) -> (Mac, Mac) {
    let a = world.legacy_mac("a");
    legacy_synced(world, &a, &NOTES);
    let b = world.legacy_mac("b");
    for mac in [&a, &b, &a] {
        legacy_sync(world, mac);
    }
    assert!(task_cells(&b.root, TASK).is_some(), "b holds a's task");
    assert_eq!(differences(&a, &b), Vec::<String>::new(), "legacy peers");
    (a, b)
}

/// Upgrades both Macs through the installer's route: A builds the store,
/// then B joins it.
pub(super) fn upgrade(world: &World, a: &Mac, b: &Mac) {
    assert_success(&world.migrate(a, OLD, NEW), "a upgrades");
    assert_eq!(sync_block(a)["protocol"], 2, "a is bound");
    queue_sync(world, a, &[]);
    world.wait_until("a's genesis is done", || genesis_done(a));
    assert_success(&world.migrate(b, OLD, NEW), "b upgrades");
    sync(world, b);
    world.wait_until("b's join is done", || join_done(b));
}

/// True when `root` holds every edit made under the new engine.
fn holds_new_engine_edits(root: &Path) -> bool {
    [A_NOTE, B_NOTE]
        .iter()
        .all(|(path, bytes)| std::fs::read(root.join(path)).is_ok_and(|held| held == *bytes))
        && task_cells(root, TASK).is_some_and(|cells| cells.iter().any(|cell| cell == "p1"))
        && task_cells(root, B_TASK).is_some()
}

/// Each Mac edits a note and a task under the new engine, and both converge.
fn edit_under_new_engine(world: &World, a: &Mac, b: &Mac) {
    write(a, A_NOTE.0, A_NOTE.1);
    let priority = ["-w", WORKSPACE, "tasks", "set", "T1", "--priority", "p1"];
    assert_success(&world.brain(a, &priority), "a edits the task");
    write(b, B_NOTE.0, B_NOTE.1);
    add_task(world, b, B_TASK);
    for mac in [a, b, a] {
        sync(world, mac);
    }
    wait_until_or(
        "both Macs hold every edit",
        || differences(a, b).is_empty() && holds_new_engine_edits(&a.root),
        || format!("differ at {:?}", differences(a, b)),
    );
}

/// Downgrades `mac` through the installer's route and checks its record.
pub(super) fn downgrade(world: &World, mac: &Mac) {
    assert_success(&world.migrate(mac, NEW, OLD), "the downgrade");
    let block = sync_block(mac);
    assert!(block.get("protocol").is_none(), "{block}");
    assert!(block.get("v2_path").is_none(), "{block}");
    assert_eq!(block["exclude"], serde_json::json!(["/brain-sync-v2/**"]));
}

/// Two Macs after the round trip, and the store as the downgrade left it.
pub(super) struct RoundTrip {
    pub(super) a: Mac,
    pub(super) b: Mac,
    pub(super) store: BTreeMap<String, Vec<u8>>,
}

/// Legacy sync, upgrade, edits under the new engine, `before_down`, the
/// downgrade of both Macs, then a legacy sync on A, on B and on A again.
pub(super) fn round_trip(world: &World, before_down: impl FnOnce(&Mac, &Mac)) -> RoundTrip {
    let (a, b) = synced_on_legacy(world);
    upgrade(world, &a, &b);
    edit_under_new_engine(world, &a, &b);
    before_down(&a, &b);
    for mac in [&a, &b] {
        downgrade(world, mac);
    }
    assert_eq!(
        std::fs::read(legacy_root(world).join(MANIFEST)).expect("the remote manifest"),
        legacy_manifest(),
        "the downgrade put the original back"
    );
    let store = contents(&world.store());
    for mac in [&a, &b, &a] {
        legacy_sync(world, mac);
    }
    RoundTrip { a, b, store }
}

/// The round trip ended with nothing lost: equal trees holding every edit
/// made under the new engine, in the legacy remote too, no conflict copy,
/// unbound records and the original remote manifest.
fn assert_nothing_lost(world: &World, trip: &RoundTrip) {
    assert_eq!(differences(&trip.a, &trip.b), Vec::<String>::new());
    for root in [&trip.a.root, &trip.b.root, &legacy_root(world)] {
        assert!(holds_new_engine_edits(root), "{}", root.display());
        let (_, untouched) = NOTES[2];
        assert_eq!(
            std::fs::read(root.join(NOTES[2].0)).expect("an untouched note"),
            untouched
        );
    }
    let copies: Vec<String> = tree(&trip.a.root)
        .into_keys()
        .filter(|path| path.contains("(conflict ") || path.contains("__brainconflict__"))
        .collect();
    assert!(copies.is_empty(), "{copies:?}");
    for mac in [&trip.a, &trip.b] {
        assert!(sync_block(mac).get("protocol").is_none());
    }
    assert_eq!(
        std::fs::read(legacy_root(world).join(MANIFEST)).expect("the remote manifest"),
        legacy_manifest()
    );
}

#[test]
fn down_returns_both_macs_to_legacy_with_nothing_lost() {
    let Some(world) = World::new() else { return };

    let trip = round_trip(&world, |_, _| {});

    assert_nothing_lost(&world, &trip);
}

#[test]
fn a_legacy_sync_after_rollback_never_touches_the_store() {
    let Some(world) = World::new() else { return };

    let trip = round_trip(&world, |_, _| {});

    for mac in [&trip.a, &trip.b] {
        assert!(
            !mac.root.join("brain-sync-v2").exists(),
            "{}",
            mac.root.display()
        );
    }
    assert!(
        trip.store.contains_key("format.json"),
        "the store was built"
    );
    assert_eq!(
        contents(&world.store()),
        trip.store,
        "the legacy syncs changed the store"
    );
}

#[test]
fn down_needs_no_data_from_the_v2_store() {
    let Some(world) = World::new() else { return };

    let trip = round_trip(&world, |a, b| {
        for mac in [a, b] {
            brain_sync::client::stop_runner(&mac.state, LIVENESS).expect("the runner stops");
        }
        for directory in ["objects", "logs", "heads"] {
            std::fs::remove_dir_all(world.store().join(directory)).expect("store data");
        }
        assert!(world.store().join("legacy-manifest.json").is_file());
    });

    assert_eq!(
        trip.store.keys().map(String::as_str).collect::<Vec<_>>(),
        ["format.json", "legacy-manifest.json"]
    );
    assert_nothing_lost(&world, &trip);
}

/// True when any segment in `store` holds `text`.
fn segments_hold(store: &Path, text: &str) -> bool {
    contents(store).iter().any(|(key, bytes)| {
        key.starts_with("logs/") && String::from_utf8_lossy(bytes).contains(text)
    })
}

#[test]
fn upgrading_again_after_a_rollback_converges() {
    let Some(world) = World::new() else { return };
    let RoundTrip { a, b, .. } = round_trip(&world, |_, _| {});
    write(&a, A_LEGACY_NOTE.0, A_LEGACY_NOTE.1);
    let notes = [
        "-w",
        WORKSPACE,
        "tasks",
        "set",
        B_TASK,
        "--notes",
        B_LEGACY_NOTES,
    ];
    assert_success(&legacy(&world, &b, &notes), "b edits a task under legacy");
    for mac in [&a, &b, &a] {
        legacy_sync(&world, mac);
    }
    assert_eq!(differences(&a, &b), Vec::<String>::new(), "legacy peers");

    for mac in [&a, &b] {
        assert_success(&world.migrate(mac, OLD, NEW), "the second upgrade");
        assert_eq!(sync_block(mac)["protocol"], 2, "bound again");
    }
    for mac in [&a, &b, &a] {
        sync(&world, mac);
    }

    wait_until_or(
        "both Macs converge",
        || differences(&a, &b).is_empty(),
        || format!("differ at {:?}", differences(&a, &b)),
    );
    for mac in [&a, &b] {
        let listed = brain_sync::client::conflicts(&mac.state).expect("the conflicts");
        assert!(listed.conflicts.is_empty(), "{:?}", listed.conflicts);
        assert_eq!(
            std::fs::read(mac.root.join(A_LEGACY_NOTE.0)).expect("the note"),
            A_LEGACY_NOTE.1
        );
        let cells = task_cells(&mac.root, B_TASK).expect("the task");
        assert!(cells.iter().any(|cell| cell == B_LEGACY_NOTES), "{cells:?}");
    }
    assert!(
        object_path(&world.store(), A_LEGACY_NOTE.1).is_file(),
        "a's note is stored"
    );
    assert!(
        segments_hold(&world.store(), B_LEGACY_NOTES),
        "b's task edit is stored"
    );
}

#[test]
fn a_mac_left_on_the_old_version_refuses_to_sync() {
    let Some(world) = World::new() else { return };
    let a = world.legacy_mac("a");
    legacy_synced(&world, &a, &NOTES);
    queue_sync(&world, &a, &[]);
    world.wait_until("a's genesis is done", || genesis_done(&a));
    brain_sync::client::stop_runner(&a.state, LIVENESS).expect("a's runner stops");
    let store = contents(&world.store());
    let manifest = std::fs::read(legacy_root(&world).join(MANIFEST)).expect("the remote manifest");
    let id = WorkspaceId::parse(WORKSPACE_ID).expect("the workspace UUID");

    let old = check_remote_manifest_identity(id, Some(&manifest), false, OLD);

    assert!(
        matches!(
            &old,
            RemoteIdentityDecision::RefuseInvalidManifest {
                error: ManifestError::IncompatibleBrainVersion { .. }
            }
        ),
        "{old:?}"
    );
    assert_eq!(
        check_remote_manifest_identity(id, Some(&manifest), false, NEW),
        RemoteIdentityDecision::Proceed,
        "this Brain still proceeds"
    );
    assert!(store.contains_key("format.json"), "a built the store");
    assert_eq!(contents(&world.store()), store, "a's store is unaffected");
}
