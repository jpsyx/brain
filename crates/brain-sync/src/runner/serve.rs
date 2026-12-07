//! The runner's loop (plan unit M4.2): each tick reads requests and hints,
//! counts frontends, starts what the scheduler says is due, steps the
//! engine, reports, and decides whether to exit.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::{Duration, Instant};

use super::attempts::StepStart;
use super::pass::{Asks, Pass, PassCounts, between_passes};
use super::report::{Activity, Reporter, phase_of};
use super::summary::Summary;
use super::{ExitReason, RunOptions};
use crate::client::{EXITING, exiting_mark};
use crate::clock::{Clock, SystemClock};
use crate::engine::{Engine, StepReport};
use crate::ledger::requests::DONE;
use crate::ledger::status::key;
use crate::ledger::{Board, Phase};
use crate::model::RelPath;
use crate::remote::RemoteCounts;
use crate::scheduler::{ScheduleEvent, ScheduleState, schedule};
use crate::testing::Crashed;

/// Done requests are deleted after a day.
pub(super) const KEEP_DONE_MS: i64 = 24 * 60 * 60 * 1_000;
/// A frontend whose heartbeat is older than this is dead.
const FRONTEND_TTL_MS: i64 = 30_000;
/// The longest sleep while a transfer is in flight.
const IN_FLIGHT_TICK: Duration = Duration::from_millis(25);
/// The largest jitter drawn; the scheduler caps it at a tenth of the interval.
const JITTER_MS: u64 = 30_000;

pub(super) struct Loop<'a> {
    pub(super) board: Board,
    pub(super) options: &'a RunOptions,
    pub(super) began: Instant,
    /// When this runner took the lock, ms since the epoch.
    pub(super) started_ms: i64,
    pub(super) schedule: ScheduleState,
    /// The newest request row read.
    pub(super) seen: i64,
    /// Requests read and not yet done, with what each asks.
    pub(super) open: BTreeMap<i64, Asks>,
    /// Hinted and requested paths waiting for the next pass.
    pub(super) buffered: BTreeSet<RelPath>,
    pub(super) pass: Option<Pass>,
    /// A discover cycle was asked for and has not completed.
    pub(super) polling: bool,
    /// Ask the engine for a discover cycle in the next step.
    pub(super) start_poll: bool,
    /// A discover-asking request arrived while a pass was already running.
    pub(super) pending_discover: bool,
    /// Revisions inserted since the last completed discover cycle.
    pub(super) discovered: usize,
    /// The last step did not settle.
    pub(super) busy: bool,
    pub(super) in_flight: usize,
    pub(super) reporter: Reporter,
    /// What the end of a pass writes.
    pub(super) summary: Summary,
    pub(super) rng: u64,
    /// The `done` stamp of the last pass, so a later pass's is later.
    pub(super) last_done: i64,
    /// Requests whose pass's discover failed (M5.2). They are served once a
    /// later discover cycle completes and a step settles.
    pub(super) awaiting: Vec<i64>,
    /// A discover cycle completed since `awaiting` last grew.
    pub(super) rechecked: bool,
    /// When the leases were last checked (M5.8).
    pub(super) leases_checked: Option<Instant>,
    /// Start timestamp and remote counts of a poll running outside a pass (M7.1).
    pub(super) poll_started: Option<(i64, RemoteCounts)>,
    /// Step counts accumulated by the current poll outside a pass (M7.1).
    pub(super) poll_counts: PassCounts,
}

impl<'a> Loop<'a> {
    pub(super) fn new(board: Board, options: &'a RunOptions, started_ms: i64) -> Self {
        Self {
            board,
            options,
            began: Instant::now(),
            started_ms,
            schedule: ScheduleState::new(options.timing()),
            seen: 0,
            open: BTreeMap::new(),
            buffered: BTreeSet::new(),
            pass: None,
            polling: false,
            start_poll: false,
            pending_discover: false,
            discovered: 0,
            busy: false,
            in_flight: 0,
            reporter: Reporter::new(),
            summary: Summary::resume(&BTreeMap::new()),
            rng: u64::from(std::process::id()) ^ started_ms.unsigned_abs() | 1,
            last_done: 0,
            awaiting: Vec::new(),
            rechecked: false,
            leases_checked: None,
            poll_started: None,
            poll_counts: PassCounts::default(),
        }
    }

    /// Time since the runner started, the scheduler's clock.
    pub(super) fn now(&self) -> Duration {
        self.began.elapsed()
    }

    /// Record one diagnostic line through the runner's sink.
    pub(super) fn log(&self, line: &str) {
        crate::log::log_line(&self.options.log, line);
    }

    pub(super) fn drive(
        &mut self,
        engine: &mut Engine,
        hints: &Receiver<Vec<RelPath>>,
    ) -> anyhow::Result<ExitReason> {
        let wall = SystemClock.now_ms();
        let stored = self.board.status_values()?;
        self.reporter.resume(&stored);
        self.summary = Summary::resume(&stored);
        self.board.report(
            &[
                (EXITING, None),
                (key::STARTED, Some(self.started_ms.to_string())),
            ],
            Some(&[]),
            wall,
        )?;
        self.board.prune_requests(wall - KEEP_DONE_MS)?;
        self.feed(ScheduleEvent::RunnerStarted { now: self.now() });
        loop {
            let stops = self.read_requests(engine)?;
            self.read_hints(hints);
            if self.check_leases(engine, false)? {
                self.feed(ScheduleEvent::LocalChange { now: self.now() });
            }
            let wall = SystemClock.now_ms();
            let count = self.board.live_frontends(wall - FRONTEND_TTL_MS)?;
            self.feed(ScheduleEvent::Frontends {
                now: self.now(),
                count,
            });
            let signalled = self.options.stop.load(Ordering::SeqCst);
            if !stops.is_empty() || signalled {
                self.mark_exiting(true)?;
                engine.shutdown();
                self.board
                    .finish_requests(&stops, SystemClock.now_ms(), DONE)?;
                return Ok(if stops.is_empty() {
                    ExitReason::Signal
                } else {
                    ExitReason::Stopped
                });
            }
            self.start_due(engine)?;
            if self.may_step() {
                self.step(engine)?;
            }
            self.show()?;
            if self.idle() && self.schedule.exit_due(self.now()) && self.leave()? {
                engine.shutdown();
                return Ok(ExitReason::Idle);
            }
            thread::sleep(self.pause());
        }
    }

    pub(super) fn feed(&mut self, event: ScheduleEvent) {
        self.schedule = schedule(&self.schedule, event);
    }

    /// Starts a pass when a capture or a reconcile is due, and a poll when
    /// one is due. While a pass runs, the due work joins it, so a long
    /// transfer never holds up a new edit; the requests it serves stay those
    /// of its start.
    fn start_due(&mut self, engine: &mut Engine) -> anyhow::Result<()> {
        let now = self.now();
        let reconcile = self.schedule.reconcile_due(now);
        if reconcile || self.schedule.capture_due(now) {
            // An `unprotect` asks for a pass: its path is resolved in it.
            self.check_leases(engine, self.pass.is_none())?;
            let hinted: Vec<RelPath> = std::mem::take(&mut self.buffered).into_iter().collect();
            engine.hint(&hinted)?;
            self.feed(ScheduleEvent::PassStarted { now, reconcile });
            if let Some(pass) = self.pass.as_mut() {
                pass.join(reconcile);
                if std::mem::take(&mut self.pending_discover) && !self.polling {
                    pass.join_discover();
                    self.polling = true;
                }
            } else {
                self.pending_discover = false;
                let asks = self
                    .open
                    .values()
                    .fold(Asks::default(), |all, asks| all.merge(*asks));
                self.polling |= asks.discover;
                if asks.repair {
                    engine.request_repair();
                }
                let covers: Vec<i64> = self.open.keys().copied().collect();
                self.log(&format!(
                    "brain-sync pass started reconcile={reconcile} requests={} discover={} repair={}",
                    covers.len(),
                    asks.discover,
                    asks.repair
                ));
                self.poll_started = None;
                self.poll_counts = PassCounts::default();
                self.pass = Some(Pass::start(
                    reconcile,
                    asks,
                    covers,
                    SystemClock.now_ms(),
                    engine.remote_counts(),
                ));
            }
        } else if std::mem::take(&mut self.pending_discover)
            && !self.polling
            && let Some(pass) = self.pass.as_mut()
        {
            pass.join_discover();
            self.polling = true;
        }
        if !self.polling && self.schedule.poll_due(now) {
            self.polling = true;
            self.start_poll = true;
            if self.pass.is_none() {
                self.poll_started = Some((SystemClock.now_ms(), engine.remote_counts()));
                self.poll_counts = PassCounts::default();
            }
        }
        Ok(())
    }

    fn step(&mut self, engine: &mut Engine) -> anyhow::Result<()> {
        let was_first = self.pass.as_ref().is_some_and(Pass::capturing);
        let mut work = match self.pass.as_mut() {
            Some(pass) => {
                if pass.capturing() {
                    self.reporter.set_phase(Phase::Capturing);
                    self.reporter
                        .flush(&mut self.board, Instant::now(), SystemClock.now_ms())?;
                }
                pass.next_work()
            }
            None => between_passes(false),
        };
        work.discover |= std::mem::take(&mut self.start_poll);
        let start = StepStart {
            wall_ms: SystemClock.now_ms(),
            remote: engine.remote_counts(),
            was_first,
        };
        match engine.step(&work) {
            Ok(report) => {
                let remote_after = engine.remote_counts();
                self.summary.note(&report);
                // On a settled step, before the pass's requests are marked
                // done, so a client that sees them done sees the new counts.
                self.summary.write(
                    engine,
                    &mut self.board,
                    Instant::now(),
                    report.settled,
                    SystemClock.now_ms(),
                )?;
                self.stepped(report, start, remote_after)
            }
            Err(error) if error.chain().any(<dyn std::error::Error>::is::<Crashed>) => Err(error),
            Err(error) => {
                // A failed step may have captured or discovered before it
                // failed.
                self.summary.invalidate();
                self.failed(&format!("{error:#}"))
            }
        }
    }

    fn stepped(
        &mut self,
        report: StepReport,
        start: StepStart,
        remote_after: RemoteCounts,
    ) -> anyhow::Result<()> {
        let now = self.now();
        let wall = SystemClock.now_ms();
        self.note_attempt_step(&report, start, remote_after, wall)?;
        self.reporter.recovered();
        self.in_flight = report.in_flight;
        self.reporter.transfers(report.transfers);
        self.discovered += report.discovered;
        if report.checked {
            let remote_changes = std::mem::take(&mut self.discovered) > 0;
            let jitter = self.jitter();
            self.feed(ScheduleEvent::Polled {
                now,
                remote_changes,
                jitter,
            });
            self.polling = false;
            self.reporter.checked(wall);
            self.rechecked = !self.awaiting.is_empty();
            if let Some(pass) = self.pass.as_mut() {
                pass.discover_error = None;
            }
        }
        if let Some(error) = &report.discover_error {
            self.poll_failed(error)?;
        }
        if let Some(repaired) = &report.repaired {
            let text = serde_json::to_string(repaired)?;
            self.board
                .report(&[(key::REPAIR, Some(text))], None, wall)?;
        }
        if report.published > 0 {
            self.reporter.published(wall);
        }
        if !report.applied.is_empty() {
            self.reporter.applied(wall);
        }
        self.busy = !report.settled;
        if !report.settled {
            return Ok(());
        }
        self.polling = false;
        let at = wall.max(self.last_done + 1);
        if std::mem::take(&mut self.rechecked) {
            self.last_done = at;
            let served = std::mem::take(&mut self.awaiting);
            self.board.finish_requests(&served, at, DONE)?;
        }
        if let Some(pass) = self.pass.take() {
            self.last_done = at;
            let counts = serde_json::to_string(&pass.counts)?;
            self.log(&format!(
                "brain-sync pass finished duration_ms={} counts={counts} served_requests={}",
                wall.saturating_sub(pass.started_ms),
                pass.covers.len()
            ));
            self.board
                .report(&[(key::LAST_PASS, Some(counts.clone()))], None, wall)?;
            let (failed, served): (Vec<i64>, Vec<i64>) = pass.covers.iter().partition(|id| {
                pass.discover_error.is_some() && self.open.get(id).is_some_and(|asks| asks.discover)
            });
            self.board.finish_served(&served, at, &counts)?;
            if let Some(error) = &pass.discover_error {
                self.board.fail_requests(&failed, error)?;
                self.awaiting.extend(&failed);
            }
            for id in &pass.covers {
                self.open.remove(id);
            }
            self.record_pass_done(&pass, remote_after, wall)?;
            self.board.prune_requests(wall - KEEP_DONE_MS)?;
        } else {
            self.record_poll_done(remote_after, wall)?;
        }
        self.feed(ScheduleEvent::PassFinished { now });
        // Requests read during the pass joined its capture but are served
        // only by a pass that starts after them: the next one.
        if !self.open.is_empty() {
            let reconcile = self.open.values().any(|asks| asks.reconcile);
            self.feed(ScheduleEvent::Requested { now, reconcile });
        }
        Ok(())
    }

    /// What the phase is derived from, apart from the backoff and the
    /// transfers, which the reporter keeps.
    fn activity(&self) -> Activity<'static> {
        Activity {
            backoff: None,
            capturing: self.pass.as_ref().is_some_and(Pass::capturing),
            discovering: self.polling,
            busy: self.busy || self.pass.is_some(),
            transfers: &[],
        }
    }

    fn show(&mut self) -> anyhow::Result<()> {
        let phase = phase_of(&Activity {
            backoff: self.reporter.backoff(),
            transfers: self.reporter.current_transfers(),
            ..self.activity()
        });
        self.reporter.set_phase(phase);
        self.reporter
            .flush(&mut self.board, Instant::now(), SystemClock.now_ms())
    }

    /// A pass or a poll runs, or the last step did not settle and no
    /// backoff is pending.
    fn may_step(&self) -> bool {
        let retry_passed = self.schedule.retry_at().is_none_or(|at| self.now() >= at);
        self.pass.is_some() || self.polling || (self.busy && retry_passed)
    }

    fn idle(&self) -> bool {
        self.pass.is_none()
            && !self.polling
            && !self.busy
            && self.in_flight == 0
            && self.open.is_empty()
            && self.awaiting.is_empty()
    }

    /// Sets `status.exiting` to this runner's mark, or clears it.
    fn mark_exiting(&mut self, exiting: bool) -> anyhow::Result<()> {
        let mark = exiting.then(|| exiting_mark(std::process::id(), self.started_ms));
        self.board
            .report(&[(EXITING, mark)], None, SystemClock.now_ms())
    }

    /// Decides to exit: marks the runner as exiting, then looks once more
    /// for a request. A client that made one before this look sees it
    /// served; one that made it after sees `exiting` and waits for the lock
    /// to be free before it starts a new runner.
    fn leave(&mut self) -> anyhow::Result<bool> {
        self.mark_exiting(true)?;
        if self.board.has_open_requests(self.seen)? {
            self.mark_exiting(false)?;
            return Ok(false);
        }
        Ok(true)
    }

    fn pause(&self) -> Duration {
        let limit = if self.in_flight > 0 {
            IN_FLIGHT_TICK
        } else if self.pass.is_some() || self.polling || self.busy {
            self.options.tick
        } else {
            self.schedule.next_wake(self.now())
        };
        limit.min(self.options.tick)
    }

    /// A random jitter, from a xorshift seeded by the process and the time.
    pub(super) fn jitter(&mut self) -> Duration {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        Duration::from_millis(self.rng % JITTER_MS)
    }
}
