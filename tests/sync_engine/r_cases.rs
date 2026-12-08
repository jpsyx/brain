//! The four reproduced lost-edit paths R1 to R4 and their three controls
//! (design 1 and 6, plan unit M5.10), as black-box flows through the
//! binary on two Macs. Each ends with both Macs' trees equal.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Output;

use serde_json::Value;

use super::support::{
    LIVENESS, Mac, WORKSPACE, World, assert_success, listing, set_sync, stdout, write,
};

const NOTE: &str = "notes/plan.md";

fn brain(world: &World, mac: &Mac, args: &[&str]) -> Output {
    let mut all = vec!["-w", WORKSPACE];
    all.extend_from_slice(args);
    let output = world.brain(mac, &all);
    assert_success(&output, &all.join(" "));
    output
}

fn sync(world: &World, mac: &Mac, args: &[&str]) {
    let mut all = vec!["sync"];
    all.extend_from_slice(args);
    brain(world, mac, &all);
}

fn read(mac: &Mac, path: &str) -> String {
    std::fs::read_to_string(mac.root.join(path)).expect("a workspace file")
}

/// Two Macs sharing the store, each with its watcher off, so only the
/// commands a test runs move edits.
fn two_macs(world: &World) -> (Mac, Mac) {
    let (a, b) = (world.mac("a"), world.mac("b"));
    for mac in [&a, &b] {
        set_sync(mac, "watch", Value::Bool(false));
        sync(world, mac, &[]);
    }
    (a, b)
}

fn conflicts(world: &World, mac: &Mac) -> Vec<Value> {
    let output = brain(world, mac, &["sync", "conflicts", "--json"]);
    let document: Value = serde_json::from_str(&stdout(&output)).expect("JSON");
    document["conflicts"].as_array().expect("conflicts").clone()
}

/// The value of `field` of task `id` on `mac`.
fn task_field(mac: &Mac, id: &str, field: &str) -> String {
    let mut reader = csv::Reader::from_path(mac.root.join("tasks/tasks.csv")).expect("the tasks");
    let headers = reader.headers().expect("a header").clone();
    let column = headers
        .iter()
        .position(|name| name == field)
        .expect("the field");
    reader
        .records()
        .map(|record| record.expect("a row"))
        .find(|record| record.get(1) == Some(id))
        .and_then(|record| record.get(column).map(str::to_owned))
        .unwrap_or_else(|| panic!("no task {id}"))
}

/// Files that are not synced by design: the workspace manifest and setup
/// claims, which setup's identity stages own, the machine-local ID counters
/// and task-store schema (clarification C4), and Brain's own scratch files.
/// Each fixture Mac writes its own manifest.
fn synced(path: &str) -> bool {
    !matches!(
        path,
        ".config/workspace.json"
            | "tasks/.tasks_next_id"
            | "tasks/.habits_next_id"
            | "tasks/SCHEMA.json"
    ) && !path.starts_with(".config/workspace-claims/")
        && !path.split('/').any(|part| part.starts_with(".brain-"))
}

fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    listing(root)
        .into_iter()
        .filter(|path| synced(path))
        .map(|path| {
            let bytes = std::fs::read(root.join(&path)).expect("a workspace file");
            (path, bytes)
        })
        .collect()
}

/// Syncs both Macs once more, then asserts their trees are equal.
fn assert_converged(world: &World, a: &Mac, b: &Mac) {
    sync(world, a, &[]);
    sync(world, b, &[]);
    sync(world, a, &[]);
    let (left, right) = (tree(&a.root), tree(&b.root));
    let differ: std::collections::BTreeSet<&String> = left
        .keys()
        .chain(right.keys())
        .filter(|path| left.get(*path) != right.get(*path))
        .collect();
    assert!(differ.is_empty(), "the trees differ at {differ:?}");
}

fn add_task(world: &World, mac: &Mac) {
    brain(
        world,
        mac,
        &[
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
}

#[test]
fn r1_a_later_note_edit_survives_its_own_earlier_upload() {
    let Some(world) = World::new() else { return };
    let (a, b) = two_macs(&world);
    write(&a, NOTE, b"first\n");
    sync(&world, &a, &[]);
    write(&a, NOTE, b"second\n");

    sync(&world, &a, &["--pull"]);

    assert_eq!(
        read(&a, NOTE),
        "second\n",
        "the pull replaced the later edit"
    );
    sync(&world, &a, &[]);
    sync(&world, &b, &[]);
    assert_eq!(read(&b, NOTE), "second\n");
    assert_eq!(conflicts(&world, &a).len(), 0);
    assert_eq!(conflicts(&world, &b).len(), 0);
    assert_converged(&world, &a, &b);
}

#[test]
fn r2_a_repeated_same_day_task_edit_survives() {
    let Some(world) = World::new() else { return };
    let (a, b) = two_macs(&world);
    add_task(&world, &a);
    sync(&world, &a, &[]);
    brain(&world, &a, &["tasks", "set", "T1", "--priority", "p1"]);
    sync(&world, &a, &[]);
    brain(&world, &a, &["tasks", "set", "T1", "--priority", "p3"]);

    sync(&world, &a, &["--pull"]);

    assert_eq!(task_field(&a, "T1", "priority"), "p3");
    sync(&world, &a, &[]);
    sync(&world, &b, &[]);
    assert_eq!(task_field(&b, "T1", "priority"), "p3");
    assert_eq!(conflicts(&world, &b).len(), 0);
    assert_converged(&world, &a, &b);
}

#[test]
fn r3_two_macs_editing_different_task_fields_keep_both() {
    let Some(world) = World::new() else { return };
    let (a, b) = two_macs(&world);
    add_task(&world, &a);
    sync(&world, &a, &[]);
    sync(&world, &b, &[]);
    for mac in [&a, &b] {
        brain_sync::client::stop_runner(&mac.state, LIVENESS).expect("the runner stops");
    }

    // Neither Mac has seen the other's edit when it makes its own.
    brain(&world, &a, &["tasks", "set", "T1", "--priority", "p1"]);
    brain(
        &world,
        &b,
        &["tasks", "set", "T1", "--notes", "Use rain water"],
    );
    sync(&world, &a, &[]);
    sync(&world, &b, &[]);
    sync(&world, &a, &[]);

    for mac in [&a, &b] {
        assert_eq!(task_field(mac, "T1", "priority"), "p1");
        assert_eq!(task_field(mac, "T1", "notes"), "Use rain water");
        assert_eq!(conflicts(&world, mac).len(), 0);
    }
    assert_converged(&world, &a, &b);
}

#[test]
fn r4_concurrent_edits_keep_both_versions() {
    let Some(world) = World::new() else { return };
    let (a, b) = two_macs(&world);
    write(&a, NOTE, b"common\n");
    sync(&world, &a, &[]);
    sync(&world, &b, &[]);
    for mac in [&a, &b] {
        brain_sync::client::stop_runner(&mac.state, LIVENESS).expect("the runner stops");
    }

    // b has not seen a's edit when it makes its own, a moment later.
    write(&a, NOTE, b"from a\n");
    sync(&world, &a, &[]);
    write(&b, NOTE, b"from b\n");
    sync(&world, &b, &[]);
    sync(&world, &a, &[]);

    for mac in [&a, &b] {
        assert_eq!(read(mac, NOTE), "from b\n", "the newer edit is current");
    }
    let listed = conflicts(&world, &a);
    assert_eq!(listed.len(), 1, "{listed:?}");
    let loser = listed[0]["losers"][0]["revision"]
        .as_str()
        .expect("the older version")
        .to_owned();
    brain(&world, &a, &["sync", "restore", NOTE, "--revision", &loser]);
    sync(&world, &b, &[]);
    for mac in [&a, &b] {
        assert_eq!(read(mac, NOTE), "from a\n", "the older edit is restored");
    }
    assert_converged(&world, &a, &b);
}

#[test]
fn control_a_note_edited_once_survives_a_pull() {
    let Some(world) = World::new() else { return };
    let (a, b) = two_macs(&world);
    write(&a, NOTE, b"only\n");
    sync(&world, &a, &[]);

    sync(&world, &a, &["--pull"]);

    assert_eq!(read(&a, NOTE), "only\n");
    sync(&world, &b, &[]);
    assert_eq!(read(&b, NOTE), "only\n");
    assert_converged(&world, &a, &b);
}

#[test]
fn control_sequential_macs_merge_different_fields() {
    let Some(world) = World::new() else { return };
    let (a, b) = two_macs(&world);
    add_task(&world, &a);
    sync(&world, &a, &[]);
    sync(&world, &b, &[]);

    brain(&world, &a, &["tasks", "set", "T1", "--priority", "p1"]);
    sync(&world, &a, &[]);
    sync(&world, &b, &[]);
    brain(
        &world,
        &b,
        &["tasks", "set", "T1", "--notes", "Use rain water"],
    );
    sync(&world, &b, &[]);
    sync(&world, &a, &[]);

    for mac in [&a, &b] {
        assert_eq!(task_field(mac, "T1", "priority"), "p1");
        assert_eq!(task_field(mac, "T1", "notes"), "Use rain water");
        assert_eq!(conflicts(&world, mac).len(), 0);
    }
    assert_converged(&world, &a, &b);
}

#[test]
fn control_same_day_edits_with_full_syncs_between_survive() {
    let Some(world) = World::new() else { return };
    let (a, b) = two_macs(&world);
    add_task(&world, &a);
    sync(&world, &a, &[]);
    for priority in ["p1", "p3"] {
        brain(&world, &a, &["tasks", "set", "T1", "--priority", priority]);
        sync(&world, &a, &[]);
        sync(&world, &b, &[]);
    }

    for mac in [&a, &b] {
        assert_eq!(task_field(mac, "T1", "priority"), "p3");
        assert_eq!(conflicts(&world, mac).len(), 0);
    }
    assert_converged(&world, &a, &b);
}
