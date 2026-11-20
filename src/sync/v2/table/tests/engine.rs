//! The adapter inside two engines that share a `MemoryRemote`: the
//! regressions the design names R2 and R3, on real task files.

use std::fs;

use brain_sync::Value;
use brain_sync::testing::MemoryRemote;

use super::mac::{Mac, pair, settle};
use super::{TASKS, TASKS_PLAIN, cell, field, uuid};

#[test]
fn r2_and_r3_on_real_task_files() {
    let (mut a, mut b) = pair();
    let notes = field(TASKS, 3, "notes");

    // R2: two edits of one cell on one day, each synced; the second stays.
    a.edit(",kitchen-garden,low,", "first note,kitchen-garden,low,");
    a.sync();
    a.edit("first note,", "second note,");
    a.sync();
    b.sync();
    a.sync();
    assert_eq!(cell(&a.cells(), &notes), "second note");
    assert_eq!(cell(&b.cells(), &notes), "second note");
    assert_eq!(a.candidates(&notes), 1);
    assert_eq!(b.candidates(&notes), 1);

    // R3: two Macs edit different fields of one row while apart.
    a.edit(",p2,2026-03-14,", ",p0,2026-03-14,");
    b.edit("second note,", "from b,");
    a.sync();
    b.sync();
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        let cells = mac.cells();
        assert_eq!(cell(&cells, &field(TASKS, 3, "priority")), "p0");
        assert_eq!(cell(&cells, &notes), "from b");
    }
    assert_eq!(a.cells(), b.cells());
}

#[test]
fn concurrent_task_creation_keeps_both_tasks_with_distinct_ids() {
    let (mut a, mut b) = pair();
    let row = |n: u32, name: &str| {
        format!(
            "{},T4,{name},,not_started,,p2,,false,,member,,,,,,,,0,2026-05-01,,2026-05-01,,",
            uuid(n)
        )
    };
    // Both Macs add a task while apart, and both give it the next ID.
    a.append(&row(80, "Mulch the beds"));
    b.append(&row(81, "Fix the gate latch"));
    a.sync();
    b.sync();
    settle(&mut a, &mut b);
    let cells = a.cells();
    assert_eq!(cells, b.cells());
    assert_eq!(cells.get(&super::row(TASKS, 80)), Some(&Value::Present));
    assert_eq!(cells.get(&super::row(TASKS, 81)), Some(&Value::Present));
    assert_eq!(cell(&cells, &field(TASKS, 80, "task_id")), "T4");
    assert_eq!(cell(&cells, &field(TASKS, 81, "task_id")), "T5");
    for mac in [&a, &b] {
        let counter = fs::read_to_string(mac.workspace.root().join("tasks/.tasks_next_id"));
        assert_eq!(counter.ok().as_deref(), Some("6\n"));
    }
}

#[test]
fn a_joining_mac_publishes_nothing_for_columns_its_source_lacks() {
    let without: String = TASKS_PLAIN
        .lines()
        .map(|line| {
            let mut cells: Vec<&str> = line.split(',').collect();
            cells.remove(22);
            cells.join(",") + "\n"
        })
        .collect();
    assert!(!without.contains("linear_issue"));
    let remote = MemoryRemote::new();
    let mut a = Mac::new(&remote, "mac-a");
    a.workspace.write(TASKS, &without);
    a.sync();
    let mut b = Mac::new(&remote, "mac-b");
    let report = b.sync();
    assert_eq!(report.published, 0, "the join published {report:?}");
    assert_eq!(b.cells(), a.cells());
    // A joining Mac appends rows sorted by `task_uuid`; the header is A's.
    let created = b.workspace.read(TASKS).expect("a created table");
    assert_eq!(created.lines().next(), without.lines().next());
}
