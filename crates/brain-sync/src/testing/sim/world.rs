//! The simulated world: replicas on one remote, their clocks, and the
//! operations that change them.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use anyhow::Context;

use super::edits::Edits;
use super::ops::Op;
use super::workspace;
use crate::config::{DEFAULT_MAX_DELETE_PERCENT, EngineConfig};
use crate::engine::{Capture, Engine, StepReport, Work};
use crate::model::{RelPath, WorkspaceId};
use crate::testing::{Crashed, Hooks, LineTable, ManualClock, MemoryRemote, Rng};

/// Where every replica's clock starts, before its skew.
const START_MS: i64 = 1_800_000_000_000;
/// The largest clock skew, either way.
const MAX_SKEW_MS: i64 = 600_000;
/// Blobs over this many bytes use the large slots.
const LARGE_THRESHOLD: u64 = 64;
/// How many steps a crash operation tries before it gives up on its point.
const CRASH_STEPS: usize = 40;

/// One replica: an engine with its own directories and skewed clock.
pub(super) struct Node {
    pub engine: Option<Engine>,
    pub clock: ManualClock,
    pub skew: i64,
    pub config: EngineConfig,
    /// A reconcile was asked for and capture has not run since (the
    /// engine's own flag, mirrored to know which edits a capture saw).
    pub want_reconcile: bool,
}

impl Node {
    pub fn engine(&mut self) -> &mut Engine {
        self.engine.as_mut().expect("an open engine")
    }

    pub fn root(&self) -> &Path {
        &self.config.root
    }
}

pub(super) struct World {
    pub remote: MemoryRemote,
    pub nodes: Vec<Node>,
    pub rng: Rng,
    /// The time every clock shows before its skew.
    pub now: i64,
    pub held: BTreeSet<&'static str>,
    pub edits: Edits,
    pub trace: bool,
    /// Step errors the run did not inject.
    pub unexpected: Vec<String>,
}

/// The test hooks every engine of the run has: polls never depend on
/// wall-clock time.
pub(super) fn base_hooks() -> Hooks {
    Hooks {
        unpaced_polls: true,
        ..Hooks::default()
    }
}

/// The table every replica has.
pub(super) fn table_path() -> RelPath {
    RelPath::new(workspace::TABLE).expect("a valid table path")
}

pub(super) fn open(node: &mut Node, remote: &MemoryRemote) -> anyhow::Result<()> {
    drop(node.engine.take());
    let mut engine = Engine::open(
        node.config.clone(),
        Box::new(remote.clone()),
        vec![Box::new(LineTable::new(table_path()))],
        Box::new(node.clock.clone()),
    )?;
    engine.set_test_hooks(base_hooks());
    node.engine = Some(engine);
    node.want_reconcile = false;
    Ok(())
}

impl World {
    pub fn new(seed: u64, base: &Path, trace: bool) -> anyhow::Result<Self> {
        let mut rng = Rng::new(seed);
        let count = 2 + usize::try_from(rng.below(3)).expect("a small count");
        let remote = MemoryRemote::new();
        let workspace = WorkspaceId(uuid::Uuid::from_u128(
            0x5151_5151_5151_4151_8151_0000_0000_0001,
        ));
        let mut nodes = Vec::with_capacity(count);
        for index in 0..count {
            let skew = i64::try_from(rng.below(2 * MAX_SKEW_MS.unsigned_abs() + 1))
                .expect("a small skew")
                - MAX_SKEW_MS;
            let dir = base.join(format!("replica-{index}"));
            let config = EngineConfig {
                workspace,
                root: dir.join("root"),
                state_dir: dir.join("state"),
                staging_dir: dir.join("staging"),
                hardware: format!("sim-hardware-{index}"),
                actor: "member".to_owned(),
                excludes: Vec::new(),
                max_size: None,
                max_delete_percent: DEFAULT_MAX_DELETE_PERCENT,
                large_threshold: LARGE_THRESHOLD,
                legacy_reuse: false,
                join_base: None,
                log: crate::log::noop_sink(),
            };
            fs::create_dir_all(&config.root).context("creating a replica root")?;
            let mut node = Node {
                engine: None,
                clock: ManualClock::new(START_MS + skew),
                skew,
                config,
                want_reconcile: false,
            };
            open(&mut node, &remote)?;
            nodes.push(node);
        }
        Ok(Self {
            remote,
            edits: Edits::new(count),
            nodes,
            rng,
            now: START_MS,
            held: BTreeSet::new(),
            trace,
            unexpected: Vec::new(),
        })
    }

    pub fn say(&self, line: &str) {
        if self.trace {
            println!("{line}");
        }
    }

    pub fn advance(&mut self, ms: i64) {
        self.now += ms;
        for node in &mut self.nodes {
            node.clock.set(self.now + node.skew);
        }
    }

    /// Applies one operation. Returns a note on what it did, for the trace.
    pub fn apply(&mut self, index: usize, op: &Op) -> anyhow::Result<String> {
        match op {
            Op::Step { replica, work } => Ok(self.step(index, *replica, *work)),
            Op::Toggle { prefix } => {
                if self.held.remove(prefix) {
                    self.remote.release(prefix);
                } else {
                    self.held.insert(prefix);
                    self.remote.hold(prefix);
                }
                Ok(String::new())
            }
            Op::Fail { calls } => {
                self.remote.fail_next(*calls);
                Ok(String::new())
            }
            Op::Crash { replica, point } => self.crash(index, *replica, *point),
            Op::Advance { ms } => {
                self.advance(*ms);
                Ok(String::new())
            }
            edit => self.edit(index, edit),
        }
    }

    /// One step of `replica`. A step error the run injected is expected;
    /// any other is recorded.
    pub fn step(&mut self, index: usize, replica: usize, work: Work) -> String {
        match self.try_step(replica, work) {
            Ok(report) => format!(" -> {}", summary(&report)),
            Err(error) => self.step_error(index, replica, &error),
        }
    }

    fn step_error(&mut self, index: usize, replica: usize, error: &anyhow::Error) -> String {
        let text = format!("{error:#}");
        if error.downcast_ref::<Crashed>().is_none() && !text.contains("injected failure") {
            self.unexpected
                .push(format!("operation {index}, replica {replica}: {text}"));
        }
        format!(" -> error: {text}")
    }

    /// One step, keeping track of which uncaptured edits its capture saw.
    pub fn try_step(&mut self, replica: usize, work: Work) -> anyhow::Result<StepReport> {
        let node = &mut self.nodes[replica];
        let contacted = node.engine().ledger().contacted()?;
        node.want_reconcile |= work.capture == Capture::Reconcile;
        let report = node.engine().step(&work)?;
        if contacted && work.capture != Capture::None {
            self.edits.captured(replica, node.want_reconcile);
            node.want_reconcile = false;
        }
        Ok(report)
    }

    /// Sets a crash point, steps until the engine stops there, and opens a
    /// new engine on the same directories, as a restart would.
    fn crash(
        &mut self,
        index: usize,
        replica: usize,
        point: crate::testing::CrashPoint,
    ) -> anyhow::Result<String> {
        self.nodes[replica].engine().set_test_hooks(Hooks {
            crash_at: Some(point),
            ..base_hooks()
        });
        let mut fired = false;
        for _ in 0..CRASH_STEPS {
            if let Err(error) = self.try_step(replica, Work::all()) {
                if error.downcast_ref::<Crashed>().is_some() {
                    fired = true;
                    break;
                }
                self.step_error(index, replica, &error);
            }
        }
        open(&mut self.nodes[replica], &self.remote)?;
        self.edits.reopened(replica);
        Ok(if fired {
            " -> crashed and reopened".to_owned()
        } else {
            " -> not reached; reopened".to_owned()
        })
    }
}

/// A short account of one step's report.
pub(super) fn summary(report: &StepReport) -> String {
    format!(
        "captured {} published {} discovered {} applied {} in flight {}{}",
        report.captured,
        report.published,
        report.discovered,
        report.applied.len(),
        report.in_flight,
        if report.settled { " settled" } else { "" }
    )
}
