//! A second Mac joining the store a first Mac's genesis built (plan unit
//! M6.3, design 5), through the real binary. Both Macs were synced by the
//! legacy engine; B holds the legacy tree, changed per test. Its first
//! runner discovers first, then adopts each local file that equals the
//! store's, installs what it lacks, publishes what only it holds, and keeps
//! both versions of what differs, the newer one current.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::time::{Duration, SystemTime};

use brain::sync::v2::migrate::report::Joined;

use super::legacy::{
    genesis_done, join_done, legacy_peer, legacy_root, legacy_synced, migration, tree,
};
use super::migration::{NOTES, differences, queue_sync};
use super::support::{
    Mac, TASKS_HEADER, WORKSPACE, World, assert_success, listing, stdout, wait_until_or, write,
};

const PLAN: &str = "notes/plan.md";

/// Mac A after its genesis from `NOTES`, `edit` applied to its root first.
fn genesis_with(world: &World, edit: impl FnOnce(&Mac)) -> Mac {
    let a = world.mac("a");
    legacy_synced(world, &a, &NOTES);
    edit(&a);
    queue_sync(world, &a, &[]);
    world.wait_until("a's genesis is done", || genesis_done(&a));
    a
}

/// Mac B holding the legacy tree, `edit` applied, after its join.
fn join_with(world: &World, edit: impl FnOnce(&Mac)) -> (Mac, Joined) {
    let b = world.mac("b");
    legacy_peer(world, &b);
    edit(&b);
    assert_success(&world.brain(&b, &["-w", WORKSPACE, "sync"]), "b joins");
    world.wait_until("b's join is done", || join_done(&b));
    let joined = migration(&b)
        .and_then(|report| report.join)
        .expect("a join");
    (b, joined)
}

fn sync(world: &World, mac: &Mac) {
    assert_success(&world.brain(mac, &["-w", WORKSPACE, "sync"]), "a sync");
}

/// Sets `path`'s modification time to `secs` after the epoch.
fn touch(mac: &Mac, path: &str, secs: u64) {
    File::options()
        .write(true)
        .open(mac.root.join(path))
        .and_then(|file| file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)))
        .expect("a modification time");
}

/// Every conflict `mac` lists, by path and field, with every version's
/// text, or its revision for a file.
fn conflicts(world: &World, mac: &Mac) -> BTreeMap<String, BTreeSet<String>> {
    let output = world.brain(mac, &["-w", WORKSPACE, "sync", "conflicts", "--json"]);
    assert_success(&output, "brain sync conflicts --json");
    let listed: serde_json::Value = serde_json::from_str(&stdout(&output)).expect("JSON");
    let mut out = BTreeMap::new();
    for conflict in listed["conflicts"].as_array().expect("conflicts") {
        let field = conflict["target"]["field"]["field"].as_str().unwrap_or("");
        let key = format!("{}{}", conflict["path"].as_str().expect("a path"), field);
        let versions = std::iter::once(&conflict["winner"])
            .chain(conflict["losers"].as_array().expect("losers"))
            .map(|version| {
                version["text"]
                    .as_str()
                    .or_else(|| version["revision"].as_str())
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect();
        out.insert(key, versions);
    }
    out
}

/// The store's files and the legacy tree's, with their bytes.
fn remote(world: &World) -> BTreeMap<String, Vec<u8>> {
    let root = legacy_root(world);
    listing(&root)
        .into_iter()
        .map(|path| {
            let bytes = std::fs::read(root.join(&path)).expect("a remote file");
            (path, bytes)
        })
        .collect()
}

#[test]
fn join_of_an_identical_mac_adopts_everything() {
    let Some(world) = World::new() else { return };
    let a = genesis_with(&world, |_| {});
    let before = remote(&world);

    let (b, joined) = join_with(&world, |_| {});

    assert!(
        joined.adopted > NOTES.len() as u64,
        "the notes and the task table: {joined:?}"
    );
    assert_eq!(
        (joined.installed, joined.published, joined.local_rows),
        (0, 0, 0),
        "{joined:?}"
    );
    assert!(joined.differing.is_empty(), "{joined:?}");
    assert!(conflicts(&world, &b).is_empty());
    assert_eq!(differences(&a, &b), Vec::<String>::new());
    assert_eq!(remote(&world), before, "the join changed the remote");
}

#[test]
fn join_with_a_newer_local_file_publishes_it() {
    let Some(world) = World::new() else { return };
    let a = genesis_with(&world, |_| {});

    let (b, joined) = join_with(&world, |b| write(b, PLAN, b"# Plan\n\nB's newer plan.\n"));

    assert_eq!(
        joined.differing.get(PLAN).map(String::as_str),
        Some("local")
    );
    let status = world.brain(&b, &["-w", WORKSPACE, "sync", "status"]);
    assert_success(&status, "brain sync status");
    let text = stdout(&status);
    assert!(text.contains("joined the store"), "{text}");
    assert!(text.contains("1 newer here"), "{text}");
    assert!(text.contains("`brain sync conflicts -w family`"), "{text}");
    sync(&world, &a);
    assert_eq!(
        std::fs::read(a.root.join(PLAN)).expect("a's plan"),
        b"# Plan\n\nB's newer plan.\n"
    );
    for mac in [&a, &b] {
        assert_eq!(conflicts(&world, mac)[PLAN].len(), 2, "the older is kept");
    }
}

#[test]
fn join_with_an_older_local_file_takes_the_remote() {
    let Some(world) = World::new() else { return };
    let a = genesis_with(&world, |_| {});

    let (b, joined) = join_with(&world, |b| {
        write(b, PLAN, b"# Plan\n\nB's old plan.\n");
        touch(b, PLAN, 1_600_000_000);
    });

    assert_eq!(
        joined.differing.get(PLAN).map(String::as_str),
        Some("remote")
    );
    let theirs = NOTES
        .iter()
        .find(|(path, _)| *path == PLAN)
        .expect("the plan")
        .1;
    assert_eq!(std::fs::read(b.root.join(PLAN)).expect("b's plan"), theirs);
    sync(&world, &a);
    assert_eq!(std::fs::read(a.root.join(PLAN)).expect("a's plan"), theirs);
    for mac in [&a, &b] {
        assert_eq!(conflicts(&world, mac)[PLAN].len(), 2, "b's is kept");
    }
}

const PROJECT: &str = "projects/home/.METADATA.json";

/// The status of the project document on `mac`.
fn project_status(mac: &Mac) -> serde_json::Value {
    let bytes = std::fs::read(mac.root.join(PROJECT)).expect("the project document");
    serde_json::from_slice::<serde_json::Value>(&bytes).expect("JSON")["status"].clone()
}

/// B holds the legacy project document, an old status beside a stale list
/// (no task is T6); A set a newer status before its genesis. B's runner
/// regenerates the list when it starts, before the join captures the
/// document, and a metadata document has no common base: the times alone
/// decide, so the regeneration must keep the document's time.
#[test]
fn join_with_an_older_stale_project_document_takes_the_remote_status() {
    let Some(world) = World::new() else { return };
    let legacy = b"{\n  \"name\": \"home\",\n  \"status\": \"in-progress\",\n  \"tasks\": [\n    \"T6\"\n  ]\n}\n";
    let a = world.mac("a");
    legacy_synced(&world, &a, &[(PROJECT, legacy.as_slice())]);
    write(
        &a,
        PROJECT,
        b"{\n  \"name\": \"home\",\n  \"status\": \"done\",\n  \"tasks\": []\n}\n",
    );
    queue_sync(&world, &a, &[]);
    world.wait_until("a's genesis is done", || genesis_done(&a));

    let (b, joined) = join_with(&world, |b| touch(b, PROJECT, 1_600_000_000));

    assert_eq!(
        joined.differing.get(PROJECT).map(String::as_str),
        Some("remote"),
        "{joined:?}"
    );
    assert_eq!(project_status(&b), "done");
    sync(&world, &a);
    assert_eq!(project_status(&a), "done");
}

/// A row of the task table with `name`, in every column of the header.
fn task_row(uuid: &str, id: &str, name: &str) -> String {
    let row: Vec<&str> = TASKS_HEADER
        .trim_end()
        .split(',')
        .map(|column| match column {
            "task_uuid" => uuid,
            "task_id" => id,
            "task_name" => name,
            "task_type" => "personal",
            "status" => "todo",
            "priority" => "p2",
            _ => "",
        })
        .collect();
    format!("{}\n", row.join(","))
}

#[test]
fn join_with_a_local_only_file_publishes_it() {
    let Some(world) = World::new() else { return };
    let a = genesis_with(&world, |_| {});

    let (b, joined) = join_with(&world, |b| {
        write(b, "notes/only-b.md", b"Only on B.\n");
        let tasks = b.root.join("tasks/tasks.csv");
        let mut text = std::fs::read_to_string(&tasks).expect("b's tasks");
        text.push_str(&task_row(
            "3b0e8f52-6c1d-4f7a-9e2b-5d4c3a2b1f00",
            "T900",
            "Sweep the porch",
        ));
        std::fs::write(&tasks, text).expect("a task only on b");
    });

    assert_eq!(joined.published, 1, "{joined:?}");
    assert_eq!(joined.local_rows, 1, "{joined:?}");
    assert!(joined.differing.is_empty(), "{joined:?}");
    sync(&world, &a);
    assert_eq!(
        std::fs::read(a.root.join("notes/only-b.md")).expect("a has it"),
        b"Only on B.\n"
    );
    let tasks = std::fs::read_to_string(a.root.join("tasks/tasks.csv")).expect("a's tasks");
    assert!(tasks.contains("Sweep the porch"), "{tasks}");
    wait_until_or(
        "both trees are equal",
        || differences(&a, &b).is_empty(),
        || format!("{:?}", differences(&a, &b)),
    );
}

#[test]
fn join_with_a_missing_local_file_installs_it() {
    let Some(world) = World::new() else { return };
    let a = genesis_with(&world, |_| {});
    let (path, bytes) = NOTES[1];

    let (b, joined) = join_with(&world, |b| {
        std::fs::remove_file(b.root.join(path)).expect("b lacks a note");
    });

    assert_eq!(joined.installed, 1, "{joined:?}");
    assert_eq!(std::fs::read(b.root.join(path)).expect("installed"), bytes);
    sync(&world, &a);
    assert_eq!(std::fs::read(a.root.join(path)).expect("a keeps it"), bytes);
    assert!(tree(&b.root).contains_key(path));
}

/// Sets `column` of the only task in `mac`'s table to `value`.
fn set_task_field(mac: &Mac, column: &str, value: &str) {
    let path = mac.root.join("tasks/tasks.csv");
    let text = std::fs::read_to_string(&path).expect("the task table");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let header: Vec<&str> = lines[0].split(',').collect();
    let at = header
        .iter()
        .position(|name| *name == column)
        .expect("the column");
    let mut cells: Vec<String> = lines[1].split(',').map(str::to_owned).collect();
    assert_eq!(cells.len(), header.len(), "a plain row: {}", lines[1]);
    value.clone_into(&mut cells[at]);
    lines[1] = cells.join(",");
    std::fs::write(&path, lines.join("\n") + "\n").expect("the edited table");
}

/// `column` of the only task in `mac`'s table.
fn task_field(mac: &Mac, column: &str) -> String {
    let text = std::fs::read_to_string(mac.root.join("tasks/tasks.csv")).expect("the task table");
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().expect("a header").split(',').collect();
    let at = header
        .iter()
        .position(|name| *name == column)
        .expect("the column");
    lines
        .next()
        .expect("a task")
        .split(',')
        .nth(at)
        .unwrap_or_default()
        .to_owned()
}

/// Each Mac changed a different field of one task since the last legacy
/// sync, B's table last. B's legacy baseline tells its edit from the cells
/// it merely still holds, so both edits survive on both Macs.
#[test]
fn join_with_different_task_fields_keeps_both() {
    let Some(world) = World::new() else { return };
    let a = genesis_with(&world, |a| set_task_field(a, "priority", "p1"));

    let (b, joined) = join_with(&world, |b| {
        set_task_field(b, "notes", "Use the big pot");
    });

    assert!(joined.differing.is_empty(), "{joined:?}");
    sync(&world, &a);
    wait_until_or(
        "both task tables are equal",
        || differences(&a, &b).is_empty(),
        || format!("{:?}", differences(&a, &b)),
    );
    for mac in [&a, &b] {
        assert_eq!(task_field(mac, "priority"), "p1", "a's edit survives");
        assert_eq!(
            task_field(mac, "notes"),
            "Use the big pot",
            "b's edit survives"
        );
        assert!(conflicts(&world, mac).is_empty(), "nothing to review");
    }
}
