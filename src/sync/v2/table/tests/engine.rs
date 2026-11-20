//! The adapter inside two engines that share a `MemoryRemote`: the
//! regressions the design names R2 and R3, on real task files.

use std::fs;
use std::time::Duration;

use brain_sync::config::{DEFAULT_LARGE_THRESHOLD, DEFAULT_MAX_DELETE_PERCENT};
use brain_sync::table::{Cells, TableAdapter};
use brain_sync::testing::{ManualClock, MemoryRemote};
use brain_sync::{Engine, EngineConfig, StepReport, Target, Value, Work};

use super::{TASKS, TASKS_PLAIN, Workspace, cell, field, read, uuid};

/// Where every replica's clock starts: later than any test file's mtime.
const NOW_MS: i64 = 1_800_000_000_000;
/// How long a sync may take before the test calls it stuck.
const LIVENESS: Duration = Duration::from_secs(30);

/// One Mac: a workspace and an engine with both table adapters.
struct Mac {
    workspace: Workspace,
    engine: Engine,
}

impl Mac {
    fn new(remote: &MemoryRemote, hardware: &str) -> Self {
        let workspace = Workspace::new();
        let state = workspace.root().with_file_name(format!("state-{hardware}"));
        let staging = workspace
            .root()
            .with_file_name(format!("staging-{hardware}"));
        let config = EngineConfig {
            workspace: brain_sync::WorkspaceId(uuid::Uuid::from_u128(0x5a0f_3c2e)),
            root: workspace.root(),
            state_dir: state,
            staging_dir: staging,
            hardware: hardware.to_owned(),
            actor: "member".to_owned(),
            // Clarification C4: the schema and the counters are not synced.
            excludes: vec![
                "/tasks/SCHEMA.json".to_owned(),
                "/tasks/.tasks_next_id".to_owned(),
                "/tasks/.habits_next_id".to_owned(),
            ],
            max_size: None,
            max_delete_percent: DEFAULT_MAX_DELETE_PERCENT,
            large_threshold: DEFAULT_LARGE_THRESHOLD,
        };
        let adapters: Vec<Box<dyn TableAdapter>> =
            vec![Box::new(workspace.tasks()), Box::new(workspace.habits())];
        let engine = Engine::open(
            config,
            Box::new(remote.clone()),
            adapters,
            Box::new(ManualClock::new(NOW_MS)),
        )
        .expect("open the engine");
        Self { workspace, engine }
    }

    fn sync(&mut self) -> StepReport {
        let report = self
            .engine
            .run_until_settled(&Work::all(), LIVENESS)
            .expect("the sync settles");
        assert!(report.settled);
        assert!(
            self.engine.pending().expect("pending rows").is_empty(),
            "{:?}",
            self.engine.pending()
        );
        report
    }

    fn cells(&self) -> Cells {
        read(&self.workspace.tasks(), &self.workspace.root(), TASKS)
    }

    /// Replaces `before` with `after` in the task table, once.
    fn edit(&self, before: &str, after: &str) {
        let text = self.workspace.read(TASKS).expect("the task table");
        assert_eq!(text.matches(before).count(), 1, "{before:?}");
        self.workspace
            .write(TASKS, &text.replacen(before, after, 1));
    }

    /// Appends a task row.
    fn append(&self, line: &str) {
        let text = self.workspace.read(TASKS).expect("the task table");
        self.workspace.write(TASKS, &format!("{text}{line}\n"));
    }

    fn candidates(&self, target: &Target) -> usize {
        self.engine
            .ledger()
            .candidates(target)
            .expect("the candidates")
            .len()
    }
}

/// Two Macs with the same task table: `a` has it first, `b` joins without
/// one and has it created.
fn pair() -> (Mac, Mac) {
    let remote = MemoryRemote::new();
    let mut a = Mac::new(&remote, "mac-a");
    a.workspace.write(TASKS, TASKS_PLAIN);
    a.sync();
    let mut b = Mac::new(&remote, "mac-b");
    b.sync();
    assert_eq!(b.cells(), a.cells());
    (a, b)
}

fn settle(a: &mut Mac, b: &mut Mac) {
    for _ in 0..3 {
        a.sync();
        b.sync();
    }
}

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
