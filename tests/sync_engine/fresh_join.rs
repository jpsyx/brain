//! A new Mac with an empty root joins the store a genesis built (plan units
//! M6.7a to M6.7c, the rehearsal's third Mac). The shapes are the ones a
//! real workspace holds: project metadata in Brain's own layouts, with and
//! without a derived `tasks` list, metadata written by hand, and a task
//! table whose rows are not in `task_uuid` order.
//!
//! The focused tests check the `tasks` family (RC1) by JSON value. The
//! whole-tree test compares by content with the rehearsal's compare: the
//! new Mac's row order (RC2) and metadata layout (RC3) may differ from the
//! genesis Mac's (decision R, M6.7c), its content may not.

use std::collections::BTreeMap;

use super::legacy::{genesis_done, join_done, legacy_synced, migration, tree};
use super::migration::queue_sync;
use super::rehearsal::content::{Differences, compare_trees};
use super::support::{Mac, TASKS_HEADER, WORKSPACE, World, assert_success, status, wait_until_or};

/// A tree's synced files by path, with their bytes.
pub(super) type Files = BTreeMap<String, Vec<u8>>;

const TASKS: &str = "tasks/tasks.csv";

/// A project as `brain project create` writes it (`project::model::save`):
/// the `Metadata` struct's field order, with an empty `tasks` list.
const PROJECT_EMPTY: &str = "{\n  \"name\": \"home__empty\",\n  \"namespace\": \"home\",\n  \"title\": \"Empty\",\n  \"status\": \"in-progress\",\n  \"priority\": \"p2\",\n  \"due\": \"none\",\n  \"directory\": \"projects/home__empty\",\n  \"tasks\": []\n}\n";

/// A project in the struct's order whose tasks the table lists.
const PROJECT_TASKS: &str = "{\n  \"name\": \"home__shed\",\n  \"namespace\": \"home\",\n  \"title\": \"Shed\",\n  \"status\": \"in-progress\",\n  \"priority\": \"p2\",\n  \"due\": \"none\",\n  \"directory\": \"projects/home__shed\",\n  \"tasks\": [\n    \"T1\",\n    \"T2\"\n  ]\n}\n";

/// A project as the legacy sync rewrote it (`rewrite_project_metadata`):
/// keys sorted, `tasks` among them.
const PROJECT_SORTED: &str = "{\n  \"directory\": \"projects/home__porch\",\n  \"due\": \"none\",\n  \"name\": \"home__porch\",\n  \"namespace\": \"home\",\n  \"priority\": \"p2\",\n  \"status\": \"in-progress\",\n  \"tasks\": [\n    \"T3\"\n  ],\n  \"title\": \"Porch\"\n}\n";

/// An archived project with an empty list, in the struct's order.
const ARCHIVED_EMPTY: &str = "{\n  \"name\": \"home__attic\",\n  \"namespace\": \"home\",\n  \"title\": \"Attic\",\n  \"status\": \"done\",\n  \"priority\": \"p3\",\n  \"due\": \"none\",\n  \"directory\": \"archive/projects/home__attic\",\n  \"tasks\": []\n}\n";

/// A project with a task in the table but no `tasks` key.
const PROJECT_BARE: &str = "{\n  \"name\": \"home__bare\",\n  \"title\": \"Bare\"\n}\n";

/// A project whose list names a task the table does not hold.
const PROJECT_STALE: &str = "{\n  \"name\": \"home__stale\",\n  \"title\": \"Stale\",\n  \"tasks\": [\n    \"T6\",\n    \"T8\"\n  ]\n}\n";

/// A resource written by hand: four spaces, a unicode escape, nested keys
/// out of order, no trailing newline.
const HAND_WRITTEN: &str =
    "{\n    \"title\": \"Caf\\u00e9 list\",\n    \"links\": {\"z\": 1, \"a\": [true, null]}\n}";

/// An area document that carries a `tasks` key of its own.
const AREA_TASKS: &str = "{\n  \"name\": \"garden\",\n  \"tasks\": [\n    \"T9\"\n  ]\n}\n";

/// A resource already in the adapter's own layout: keys sorted, pretty.
const ADAPTER_LAYOUT: &str = "{\n  \"kind\": \"resource\",\n  \"title\": \"Recipes\"\n}\n";

const SHAPES: [(&str, &str); 9] = [
    ("projects/home__empty/.METADATA.json", PROJECT_EMPTY),
    ("projects/home__shed/.METADATA.json", PROJECT_TASKS),
    ("projects/home__porch/.METADATA.json", PROJECT_SORTED),
    (
        "archive/projects/home__attic/.METADATA.json",
        ARCHIVED_EMPTY,
    ),
    ("projects/home__bare/.METADATA.json", PROJECT_BARE),
    ("projects/home__stale/.METADATA.json", PROJECT_STALE),
    ("resources/cafes/.METADATA.json", HAND_WRITTEN),
    ("areas/garden/.METADATA.json", AREA_TASKS),
    ("resources/recipes/.METADATA.json", ADAPTER_LAYOUT),
];

/// The generated skill directories, which each Mac renders and the engine
/// never syncs.
const GENERATED: [&str; 4] = [
    ".agents/skills/",
    ".claude/skills/",
    ".codex/skills/",
    ".opencode/skills/",
];

/// A task row in every column of the header.
fn row(uuid: &str, id: &str, project: &str) -> String {
    let cells: Vec<&str> = TASKS_HEADER
        .trim_end()
        .split(',')
        .map(|column| match column {
            "task_uuid" => uuid,
            "task_id" => id,
            "task_name" => "Sort the shelf",
            "task_type" => "personal",
            "status" => "todo",
            "priority" => "p2",
            "project" => project,
            "created_date" | "last_touched" => "2026-11-01",
            _ => "",
        })
        .collect();
    format!("{}\n", cells.join(","))
}

/// Five tasks whose file order is not their `task_uuid` order.
pub(super) fn tasks() -> String {
    let mut table = TASKS_HEADER.to_owned();
    for (uuid, id, project) in [
        ("f0a1b2c3-0000-4000-8000-000000000001", "T1", "home__shed"),
        ("a0a1b2c3-0000-4000-8000-000000000002", "T2", "home__shed"),
        ("c0a1b2c3-0000-4000-8000-000000000003", "T3", "home__porch"),
        ("e0a1b2c3-0000-4000-8000-000000000005", "T5", "home__bare"),
        ("b0a1b2c3-0000-4000-8000-000000000006", "T6", "home__stale"),
    ] {
        table.push_str(&row(uuid, id, project));
    }
    table
}

/// Mac A after a genesis from `shapes` and the task table.
fn genesis(world: &World, shapes: &[(&str, &str)]) -> Mac {
    genesis_with(world, shapes, &tasks())
}

/// Mac A after a genesis from `shapes` and the task table `table`.
pub(super) fn genesis_with(world: &World, shapes: &[(&str, &str)], table: &str) -> Mac {
    let a = world.mac("a");
    let mut files: Vec<(&str, &[u8])> = shapes
        .iter()
        .map(|(path, text)| (*path, text.as_bytes()))
        .collect();
    files.push((TASKS, table.as_bytes()));
    files.push(("tasks/.tasks_next_id", b"7\n"));
    legacy_synced(world, &a, &files);
    queue_sync(world, &a, &[]);
    world.wait_until("a's genesis is done", || genesis_done(&a));
    a
}

/// Mac C, an empty root that creates its task store, joins and settles.
pub(super) fn join_empty(world: &World) -> Mac {
    let c = world.mac("c");
    std::fs::remove_dir_all(c.root.join("tasks")).expect("an empty root on c");
    assert_success(
        &world.brain(&c, &["-w", WORKSPACE, "tasks", "today", "--no-tui"]),
        "an ordinary command on c",
    );
    assert_success(&world.brain(&c, &["-w", WORKSPACE, "sync"]), "c joins");
    wait_until_or(
        "c's join is done and c is idle",
        || {
            join_done(&c) && {
                let now = status(&c);
                now.phase == brain_sync::client::Phase::Idle
                    && now.outbox == 0
                    && now.transfers.is_empty()
            }
        },
        || format!("{:?}", status(&c)),
    );
    c
}

/// Every synced file of `mac` but the generated skill directories.
pub(super) fn synced(mac: &Mac) -> Files {
    let mut files = tree(&mac.root);
    files.retain(|path, _| !GENERATED.iter().any(|dir| path.starts_with(dir)));
    files
}

/// The JSON value of the document at `path` on `mac`, `None` when absent.
fn json(mac: &Mac, path: &str) -> Option<serde_json::Value> {
    let bytes = std::fs::read(mac.root.join(path)).ok()?;
    Some(serde_json::from_slice(&bytes).expect("a JSON document"))
}

/// The `tasks` value of the document at `path` on `mac`.
fn listed(mac: &Mac, path: &str) -> serde_json::Value {
    json(mac, path).map_or(serde_json::Value::Null, |value| value["tasks"].clone())
}

/// Each of `paths` holds the same JSON value on `c` as on `a`.
fn same_json(a: &Mac, c: &Mac, paths: &[&str]) {
    for path in paths {
        assert!(json(a, path).is_some(), "{path} is missing on a");
        assert_eq!(json(c, path), json(a, path), "{path}");
    }
}

/// RC1a: Brain's writers give every project a `tasks` list, an empty one
/// included, so a Mac that installs a project's document gives it one too.
#[test]
fn a_new_mac_keeps_a_projects_empty_list() {
    let Some(world) = World::new() else { return };
    let shapes = [SHAPES[0], SHAPES[3]];
    let a = genesis(&world, &shapes);

    let c = join_empty(&world);

    for (path, _) in shapes {
        assert_eq!(listed(&c, path), serde_json::json!([]), "{path}");
    }
    same_json(&a, &c, &shapes.map(|(path, _)| path));
}

/// RC1b: only a project's list is derived. Another document's `tasks` key
/// is its own and reaches the new Mac like any other key.
#[test]
fn a_new_mac_receives_another_documents_tasks_key() {
    let Some(world) = World::new() else { return };
    let shapes = [SHAPES[7]];
    let a = genesis(&world, &shapes);

    let c = join_empty(&world);

    assert_eq!(listed(&c, SHAPES[7].0), serde_json::json!(["T9"]));
    same_json(&a, &c, &[SHAPES[7].0]);
}

/// RC1c: the genesis Mac's runner regenerates the project lists from the
/// tables when it starts, as the new Mac derives them when it installs, so
/// a stale or a missing list is not kept on one Mac only.
#[test]
fn the_genesis_mac_regenerates_stale_and_missing_lists_at_start() {
    let Some(world) = World::new() else { return };
    let shapes = [SHAPES[4], SHAPES[5]];
    let a = genesis(&world, &shapes);

    assert_eq!(listed(&a, SHAPES[4].0), serde_json::json!(["T5"]));
    assert_eq!(listed(&a, SHAPES[5].0), serde_json::json!(["T6"]));
    let c = join_empty(&world);

    same_json(&a, &c, &shapes.map(|(path, _)| path));
}

/// M6.7d (a): the genesis Mac's table holds a display ID twice and two
/// tasks with none, as Brain's own task writers leave them. A new Mac
/// installs those rows as they are: the domain rules act only on rows a
/// write brings together, so it renumbers nothing and publishes nothing, and
/// the genesis Mac's table is never rewritten for it.
#[test]
fn a_new_mac_keeps_the_display_ids_the_genesis_mac_holds() {
    let Some(world) = World::new() else { return };
    let mut table = tasks();
    for (uuid, id) in [
        ("d0a1b2c3-0000-4000-8000-000000000007", "T3"),
        ("90a1b2c3-0000-4000-8000-000000000008", ""),
        ("80a1b2c3-0000-4000-8000-000000000009", ""),
    ] {
        table.push_str(&row(uuid, id, "home__porch"));
    }
    let a = genesis_with(&world, &[], &table);

    let c = join_empty(&world);

    let differences = by_content(&synced(&a), &synced(&c));
    assert!(
        differences.equal_in_content(),
        "C differs from A in content: {differences:?}\n-- C's table:\n{}",
        String::from_utf8_lossy(&synced(&c)[TASKS])
    );
    assert_eq!(
        status(&c).last_publish_ms,
        None,
        "C published nothing: it adopted or installed every file"
    );
}

/// A change to one file's text.
type Edit = fn(&str) -> String;

/// The rehearsal's compare on two trees held in memory.
pub(super) fn by_content(left: &Files, right: &Files) -> Differences {
    compare_trees(left, right, |path| {
        Some((left[path].clone(), right[path].clone()))
    })
}

/// RC2 and RC3, decision R: a new Mac may lay out a table or a metadata
/// document differently from the genesis Mac (rows by `task_uuid`, keys in
/// the adapter's order), since no Brain code gives row, key or column order
/// meaning; it must hold the same files with the same content.
#[test]
fn a_new_mac_ends_equal_in_content_to_the_genesis_mac() {
    let Some(world) = World::new() else { return };
    let a = genesis(&world, &SHAPES);

    let c = join_empty(&world);

    let (left, right) = (synced(&a), synced(&c));
    let differences = by_content(&left, &right);
    let show = |files: &Files, path: &str| {
        files.get(path).map_or_else(
            || "<absent>".to_owned(),
            |bytes| String::from_utf8_lossy(bytes).into_owned(),
        )
    };
    let shown: Vec<String> = [
        &differences.only_left,
        &differences.only_right,
        &differences.differing,
    ]
    .into_iter()
    .flatten()
    .map(|path| {
        format!(
            "{path}\n-- A:\n{}\n-- C:\n{}",
            show(&left, path),
            show(&right, path)
        )
    })
    .collect();
    assert!(
        differences.equal_in_content(),
        "C differs from A in content: {differences:?}; C's join: {:?}\n{}",
        migration(&c).and_then(|report| report.join),
        shown.join("\n")
    );
    for laid_out in [TASKS, SHAPES[6].0] {
        assert!(
            differences.layout_only.iter().any(|path| path == laid_out),
            "{laid_out} is laid out otherwise on C: {differences:?}"
        );
    }

    // The compare is not blind to layout's neighbours: a changed cell, a
    // changed JSON value and a duplicated row on C each still differ.
    let shed = SHAPES[1].0;
    let edits: [(&str, Edit); 3] = [
        (TASKS, |text| {
            text.replacen("Sort the shelf", "Sort the shelves", 1)
        }),
        (shed, |text| text.replacen("\"Shed\"", "\"Barn\"", 1)),
        (TASKS, |text| {
            let last = text.lines().last().expect("a row");
            format!("{text}{last}\n")
        }),
    ];
    for (path, edit) in edits {
        let mut changed = right.clone();
        let text = String::from_utf8(changed[path].clone()).expect("UTF-8");
        let edited = edit(&text);
        assert_ne!(edited, text, "the edit of {path} applies");
        changed.insert(path.to_owned(), edited.into_bytes());
        assert_eq!(
            by_content(&left, &changed).differing,
            [path],
            "an edit of {path} on C"
        );
    }
}
