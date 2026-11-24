//! The engine facade (plan contract 5.8): one non-blocking `step` that runs
//! capture, the publish pump, the discover pump, resolve and the materialize
//! pump, in that order.
//!
//! Paths a table adapter claims are documents (M3.2): captured and written
//! as cells, never as files.

mod drive;
mod store;
mod sweep;
mod work;

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;

use anyhow::{Context, bail};

use crate::capture::{self, DeleteGuard, Policy, Scope};
use crate::clock::Clock;
use crate::config::{EngineConfig, Paths};
use crate::conflicts::{self, Conflict};
use crate::discover::Discoverer;
use crate::ledger::{Ledger, PendingKind, PendingRow};
use crate::materialize::{self, Materializer};
use crate::model::{RelPath, RevisionId, Target, WorkspaceId};
use crate::publish::Publisher;
use crate::remote::Remote;
use crate::repair::Repair;
use crate::table::TableAdapter;
use crate::testing::Hooks;
use crate::transfer::Transfers;
use drive::{crashed, discover};
use store::StoreCheck;

pub use work::{Capture, StepReport, TransferProgress, Work};

/// What every stage works with during one step.
pub(crate) struct Ctx<'a> {
    pub ledger: &'a mut Ledger,
    pub remote: &'a dyn Remote,
    pub clock: &'a dyn Clock,
    pub paths: &'a Paths,
    pub policy: &'a Policy,
    pub hooks: &'a mut Hooks,
    /// Who local revisions are recorded as.
    pub actor: &'a str,
    /// The transfer slots every pump starts and polls its jobs in.
    pub transfers: &'a mut Transfers,
    /// The adapters whose claimed paths are documents.
    pub adapters: &'a [Box<dyn TableAdapter>],
    /// How this step treats tombstones.
    pub guard: DeleteGuard,
}

type AppliedCallback = Box<dyn FnMut(&[RelPath]) + Send>;
type SettledCallback = Box<dyn FnMut() + Send>;

/// One workspace's sync engine on one machine.
pub struct Engine {
    workspace: WorkspaceId,
    actor: String,
    max_delete_percent: u8,
    paths: Paths,
    policy: Policy,
    ledger: Ledger,
    remote: Box<dyn Remote>,
    adapters: Vec<Box<dyn TableAdapter>>,
    clock: Box<dyn Clock>,
    store: StoreCheck,
    hints: BTreeSet<RelPath>,
    /// A reconcile capture was asked for and has not run yet.
    want_reconcile: bool,
    /// A discover cycle was asked for and has not started yet.
    want_discover: bool,
    publisher: Publisher,
    discoverer: Discoverer,
    materializer: Materializer,
    on_applied: Option<AppliedCallback>,
    on_settled: Option<SettledCallback>,
    /// Installs recovery finished and no step has reported yet (M5.6).
    recovered: Vec<RelPath>,
    /// A repair `request_repair` asked for (M5.2).
    repair: Option<Repair>,
    hooks: Hooks,
    transfers: Transfers,
}

impl Engine {
    /// Opens the ledger and creates the local directories of contract 5.8.
    /// Refuses a staging directory on another device than the root. Paths
    /// one of `adapters` claims are documents.
    pub fn open(
        config: EngineConfig,
        remote: Box<dyn Remote>,
        adapters: Vec<Box<dyn TableAdapter>>,
        clock: Box<dyn Clock>,
    ) -> anyhow::Result<Self> {
        let paths = Paths::new(&config);
        let root = fs::metadata(&config.root)
            .with_context(|| format!("the workspace root {}", config.root.display()))?;
        if !root.is_dir() {
            bail!(
                "the workspace root {} is not a directory",
                config.root.display()
            );
        }
        for dir in [config.state_dir.as_path(), config.staging_dir.as_path()]
            .into_iter()
            .chain(paths.dirs())
        {
            fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let staging = fs::metadata(&config.staging_dir)?;
        if staging.dev() != root.dev() {
            bail!(
                "the staging directory {} is on another device than the workspace root {}",
                config.staging_dir.display(),
                config.root.display()
            );
        }
        let mut ledger = Ledger::open(&config.state_dir, config.workspace, &config.hardware)?;
        let policy = Policy::new(&config);
        ledger.set_policy(policy.fingerprint())?;
        // A refused exclude pattern is one row for the whole workspace.
        match policy.invalid() {
            Some(why) => ledger.set_pending(".", PendingKind::Unsupported, &why, clock.now_ms())?,
            None => ledger.clear_pending(".", &[PendingKind::Unsupported])?,
        }
        let mut engine = Self {
            workspace: config.workspace,
            actor: config.actor,
            max_delete_percent: config.max_delete_percent,
            paths,
            policy,
            ledger,
            remote,
            adapters,
            clock,
            store: StoreCheck::default(),
            hints: BTreeSet::new(),
            want_reconcile: false,
            want_discover: false,
            publisher: Publisher::default(),
            discoverer: Discoverer::default(),
            materializer: Materializer::default(),
            on_applied: None,
            on_settled: None,
            recovered: Vec::new(),
            repair: None,
            hooks: Hooks::default(),
            transfers: Transfers::new(config.large_threshold),
        };
        engine.recover()?;
        Ok(engine)
    }

    /// Finishes or undoes the installs a previous process left in the apply
    /// journal, then removes what it left in the state and staging
    /// directories.
    fn recover(&mut self) -> anyhow::Result<()> {
        let mut ctx = Ctx {
            ledger: &mut self.ledger,
            remote: self.remote.as_ref(),
            clock: self.clock.as_ref(),
            paths: &self.paths,
            policy: &self.policy,
            hooks: &mut self.hooks,
            actor: &self.actor,
            transfers: &mut self.transfers,
            adapters: &self.adapters,
            guard: DeleteGuard {
                max_percent: self.max_delete_percent,
                confirmed: false,
            },
        };
        let finished = materialize::recover(&mut ctx)?;
        materialize::sweep(&ctx)?;
        sweep::sweep(ctx.ledger, ctx.paths)?;
        self.recovered.extend(finished);
        Ok(())
    }

    /// The ledger, for reading.
    #[must_use]
    pub const fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    /// Paths to capture on the next step that captures.
    pub fn hint(&mut self, paths: &[RelPath]) -> anyhow::Result<()> {
        self.hints.extend(paths.iter().cloned());
        Ok(())
    }

    /// Every problem the engine reports per path, for status.
    pub fn pending(&self) -> anyhow::Result<Vec<PendingRow>> {
        self.ledger.pending()
    }

    /// Every open conflict: each target whose candidates hold two or more
    /// distinct values, sorted by target.
    pub fn conflicts(&self) -> anyhow::Result<Vec<Conflict>> {
        conflicts::list(&self.ledger)
    }

    /// Makes the candidate `loser` of `target` current again: records a
    /// local revision with its value that observes every candidate. Refuses
    /// a revision that is not a current candidate.
    pub fn restore(&mut self, target: &Target, loser: &RevisionId) -> anyhow::Result<()> {
        let now = self.clock.now_ms();
        conflicts::choose(&mut self.ledger, &self.actor, now, target, Some(loser))
    }

    /// Keeps the winner of `target`: records a local revision with its value
    /// that observes every candidate.
    pub fn dismiss(&mut self, target: &Target) -> anyhow::Result<()> {
        let now = self.clock.now_ms();
        conflicts::choose(&mut self.ledger, &self.actor, now, target, None)
    }

    /// Cancels every running transfer job. A later step starts what is
    /// still needed again.
    pub fn shutdown(&mut self) {
        self.transfers.shutdown(self.remote.as_ref());
    }

    #[doc(hidden)]
    pub fn set_test_hooks(&mut self, hooks: Hooks) {
        self.transfers.set_unpaced(hooks.unpaced_polls);
        self.hooks = hooks;
    }

    /// Asks for the remote consistency check of `brain sync repair` (M5.2):
    /// it runs on the steps after the next reconcile capture, and a step
    /// does not settle until it reports in `StepReport::repaired`.
    pub fn request_repair(&mut self) {
        self.repair.get_or_insert_with(Repair::new);
    }

    /// Called once per step with every path that step installed or removed.
    pub fn on_applied(&mut self, callback: AppliedCallback) {
        self.on_applied = Some(callback);
    }

    /// Called after every step that settled, after that step's
    /// `on_applied` (M5.6: Brain's applied-path hooks run once per pass).
    pub fn on_settled(&mut self, callback: SettledCallback) {
        self.on_settled = Some(callback);
    }

    /// One pass. Starts and polls transfer jobs. Never waits for one.
    ///
    /// A requested reconcile or discover that cannot run yet (the store check
    /// is still running, or capture waits for first contact) is remembered
    /// and runs on a later step.
    pub fn step(&mut self, work: &Work) -> anyhow::Result<StepReport> {
        self.want_reconcile |= work.capture == Capture::Reconcile;
        self.want_discover |= work.discover;
        let contacted = self.ledger.contacted()?;
        // Capture waits for first contact (C16), so asking for it asks for
        // the discover cycle that makes it.
        if !contacted && work.capture != Capture::None && !self.discoverer.busy() {
            self.want_discover = true;
        }
        let remote_work = work.publish
            || work.materialize
            || self.want_discover
            || self.discoverer.busy()
            || self.transfers.in_flight() > 0;
        let mut ctx = Ctx {
            ledger: &mut self.ledger,
            remote: self.remote.as_ref(),
            clock: self.clock.as_ref(),
            paths: &self.paths,
            policy: &self.policy,
            hooks: &mut self.hooks,
            actor: &self.actor,
            transfers: &mut self.transfers,
            adapters: &self.adapters,
            guard: DeleteGuard {
                max_percent: self.max_delete_percent,
                confirmed: work.confirm_deletes,
            },
        };
        // A remote that lost its jobs: every pump starts its work again.
        ctx.transfers.begin_step();
        ctx.transfers.check_generation(ctx.remote)?;
        // Installs a failed step left half done are settled before capture
        // looks at their paths.
        if !ctx.ledger.applies()?.is_empty() || !ctx.ledger.document_writes()?.is_empty() {
            let finished = materialize::recover(&mut ctx)?;
            self.recovered.extend(finished);
        }
        let ready = if remote_work {
            self.store.poll(&mut ctx, self.workspace)?
        } else {
            self.store.ready()
        };
        let mut report = StepReport::default();

        let scope = if self.want_reconcile {
            Some(Scope::All(&self.hints))
        } else if self.hints.is_empty() {
            None
        } else {
            Some(Scope::Paths(&self.hints))
        };
        if let Some(scope) = scope.filter(|_| contacted && work.capture != Capture::None) {
            let pass = capture::run(&mut ctx, &self.actor, &scope)?;
            report.captured = pass.recorded;
            report.hashed = pass.hashed;
            self.want_reconcile = false;
            self.hints.clear();
            self.hints.extend(pass.retry);
        }

        if ready {
            report.published = self.publisher.pump(&mut ctx, work.publish)?;
            let start = self.want_discover && !self.discoverer.busy();
            self.want_discover &= !start;
            match discover(
                &mut self.discoverer,
                &mut self.materializer,
                start,
                &mut ctx,
            ) {
                Ok(found) => {
                    report.discovered = found.inserted;
                    report.checked = found.completed;
                    if found.completed && !contacted {
                        ctx.ledger.set_contacted()?;
                    }
                }
                // Before first contact capture waits for the cycle, so its
                // failure stays the step's error and the step's backoff.
                Err(error) if contacted && !crashed(&error) => {
                    report.discover_error = Some(format!("{error:#}"));
                }
                Err(error) => {
                    self.want_discover |= start && !self.discoverer.busy();
                    return Err(error);
                }
            }
        }

        if ready && contacted && !self.want_reconcile {
            if let Some(repair) = self.repair.as_mut() {
                report.repaired = repair.pump(&mut ctx, &mut self.publisher)?;
                if report.repaired.is_some() {
                    self.repair = None;
                }
            }
        }

        self.materializer.refresh(&mut ctx)?;
        if ready {
            // Lazy fetch: a running discover cycle may supersede a winner.
            let fetch = !self.discoverer.busy();
            let done = self.materializer.pump(&mut ctx, work.materialize, fetch)?;
            report.applied = done.applied;
            self.hints.extend(done.hints);
        }
        // Installs recovery finished count as this step's (M5.6).
        if !self.recovered.is_empty() {
            let mut applied = std::mem::take(&mut self.recovered);
            applied.append(&mut report.applied);
            report.applied = applied;
        }
        if !report.applied.is_empty() {
            if let Some(callback) = self.on_applied.as_mut() {
                callback(&report.applied);
            }
        }

        report.in_flight = self.transfers.in_flight();
        report.transfers = self.transfers.progress();
        let capture_done =
            work.capture == Capture::None || (!self.want_reconcile && self.hints.is_empty());
        report.deferred = self.publisher.deferred();
        let publish_done = !work.publish
            || (self.publisher.in_flight() == 0 && self.ledger.outbox()?.len() == report.deferred);
        let discover_done = !self.want_discover && !self.discoverer.busy();
        let materialize_done = !work.materialize || self.materializer.idle();
        report.settled = (ready || !remote_work)
            && self.repair.is_none()
            && capture_done
            && publish_done
            && discover_done
            && materialize_done;
        if report.settled {
            if let Some(callback) = self.on_settled.as_mut() {
                callback();
            }
        }
        Ok(report)
    }
}
