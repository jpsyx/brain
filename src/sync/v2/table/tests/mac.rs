//! One Mac for engine-level tests: a workspace and an engine with every
//! adapter Brain gives it, on a `MemoryRemote` the Macs share.

use std::fs::{self, File};
use std::time::{Duration, SystemTime};

use brain_sync::config::{DEFAULT_LARGE_THRESHOLD, DEFAULT_MAX_DELETE_PERCENT};
use brain_sync::table::Cells;
use brain_sync::testing::{ManualClock, MemoryRemote};
use brain_sync::{Engine, EngineConfig, StepReport, Target, Work};

use super::{TASKS, TASKS_PLAIN, Workspace, read};
use crate::sync::v2::table::adapters;

/// Where every replica's clock starts: later than any test file's mtime.
pub(super) const NOW_MS: i64 = 1_800_000_000_000;
/// How long a sync may take before the test calls it stuck.
const LIVENESS: Duration = Duration::from_secs(30);

/// One Mac: a workspace, its engine and the engine's clock.
pub(super) struct Mac {
    pub(super) workspace: Workspace,
    pub(super) engine: Engine,
    pub(super) clock: ManualClock,
}

impl Mac {
    pub(super) fn new(remote: &MemoryRemote, hardware: &str) -> Self {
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
            legacy_reuse: false,
            join_base: None,
        };
        let clock = ManualClock::new(NOW_MS);
        let engine = Engine::open(
            config,
            Box::new(remote.clone()),
            adapters(&workspace.context),
            Box::new(clock.clone()),
        )
        .expect("open the engine");
        Self {
            workspace,
            engine,
            clock,
        }
    }

    pub(super) fn sync(&mut self) -> StepReport {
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

    pub(super) fn cells(&self) -> Cells {
        read(&self.workspace.tasks(), &self.workspace.root(), TASKS)
    }

    /// Replaces `before` with `after` in the file at `path`, once.
    pub(super) fn replace(&self, path: &str, before: &str, after: &str) {
        let text = self.workspace.read(path).expect("the file");
        assert_eq!(text.matches(before).count(), 1, "{before:?}");
        self.workspace.write(path, &text.replacen(before, after, 1));
    }

    /// Replaces `before` with `after` in the task table, once.
    pub(super) fn edit(&self, before: &str, after: &str) {
        self.replace(TASKS, before, after);
    }

    /// Sets the modification time of the file at `path`.
    pub(super) fn touch(&self, path: &str, ms: i64) {
        let at = SystemTime::UNIX_EPOCH
            + Duration::from_millis(u64::try_from(ms).expect("a time after the epoch"));
        File::options()
            .write(true)
            .open(self.workspace.root().join(path))
            .and_then(|file| file.set_modified(at))
            .expect("set the modification time");
    }

    /// Removes the file at `path`.
    pub(super) fn delete(&self, path: &str) {
        fs::remove_file(self.workspace.root().join(path)).expect("remove the file");
    }

    /// Appends a task row.
    pub(super) fn append(&self, line: &str) {
        let text = self.workspace.read(TASKS).expect("the task table");
        self.workspace.write(TASKS, &format!("{text}{line}\n"));
    }

    pub(super) fn candidates(&self, target: &Target) -> usize {
        self.engine
            .ledger()
            .candidates(target)
            .expect("the candidates")
            .len()
    }
}

/// Two Macs with the same task table: `a` has it first, `b` joins without
/// one and has it created.
pub(super) fn pair() -> (Mac, Mac) {
    let remote = MemoryRemote::new();
    let mut a = Mac::new(&remote, "mac-a");
    a.workspace.write(TASKS, TASKS_PLAIN);
    a.sync();
    let mut b = Mac::new(&remote, "mac-b");
    b.sync();
    assert_eq!(b.cells(), a.cells());
    (a, b)
}

pub(super) fn settle(a: &mut Mac, b: &mut Mac) {
    for _ in 0..3 {
        a.sync();
        b.sync();
    }
}
