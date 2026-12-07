//! The runner (plan unit M4.2, contract 5.10, design 4.7).
//!
//! One loop around `Engine::step` per workspace. It reads durable request
//! rows and watcher hints, asks the scheduler what is due, steps the engine,
//! and writes what it is doing. It never waits on a transfer.
//!
//! The process that holds the election lock (see `election`) runs it. It
//! returns when a `Stop` request or the `stop` flag asks it to, or when the
//! scheduler says it has been idle with no frontend for `idle_exit`.

mod attempts;
mod election;
mod failure;
pub(crate) mod pass;
mod report;
mod requests;
mod serve;
mod summary;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crate::clock::{Clock, SystemClock};
use crate::engine::Engine;
use crate::ledger::{Board, Phase};
use crate::model::RelPath;
use crate::scheduler::Timing;
use serve::Loop;

pub use election::{LOCK_FILE, RunnerInfo, RunnerLock, owner, try_lock, try_lock_with_log};
pub use pass::PassCounts;

/// How the runner is paced.
#[derive(Clone)]
pub struct RunOptions {
    /// Quiet time after the last hint before a capture.
    pub debounce: Duration,
    /// Idle time with no frontend before the runner exits. 60 s in production.
    pub idle_exit: Duration,
    /// The longest sleep between two looks at the request rows. 250 ms in
    /// production.
    pub tick: Duration,
    /// How often to reconcile while a frontend is alive. 60 min in production.
    pub reconcile_every: Duration,
    /// The wait after a first failed pass, doubling to 300 s. 5 s in
    /// production (M4.2: shorter in tests).
    pub retry: Duration,
    /// Set by a signal handler: the runner stops at its next tick.
    pub stop: Arc<AtomicBool>,
    /// Where diagnostic lines go. [`RunOptions::new`] defaults it to
    /// [`crate::log::noop_sink`]; a host that wants runner lines installs
    /// its own sink (usually the same one as the engine's).
    pub log: crate::log::LogSink,
}

impl std::fmt::Debug for RunOptions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RunOptions")
            .field("debounce", &self.debounce)
            .field("idle_exit", &self.idle_exit)
            .field("tick", &self.tick)
            .field("reconcile_every", &self.reconcile_every)
            .field("retry", &self.retry)
            .field("stop", &self.stop)
            .field("log", &"<sink>")
            .finish()
    }
}

impl RunOptions {
    /// Production pacing with `debounce`.
    #[must_use]
    pub fn new(debounce: Duration, stop: Arc<AtomicBool>) -> Self {
        let timing = Timing::new(debounce);
        Self {
            debounce,
            idle_exit: timing.idle_exit,
            tick: Duration::from_millis(250),
            reconcile_every: timing.reconcile_every,
            retry: timing.retry,
            stop,
            log: crate::log::noop_sink(),
        }
    }

    pub(crate) const fn timing(&self) -> Timing {
        Timing {
            debounce: self.debounce,
            idle_exit: self.idle_exit,
            reconcile_every: self.reconcile_every,
            retry: self.retry,
        }
    }
}

/// Why `run` returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitReason {
    /// Nothing to do and no frontend alive for `idle_exit`.
    Idle,
    /// A `Stop` request.
    Stopped,
    /// The `stop` flag.
    Signal,
}

/// Runs `engine` until it is asked to stop or has been idle long enough.
///
/// It marks itself exiting and shuts the engine down (cancelling its
/// transfers), then drops the engine, and only then releases `lock`, so a
/// new runner never meets this one's transport. `hints` carries watcher paths; a closed channel is no hints.
///
/// A step error is recorded and retried with backoff. An error of the
/// ledger, or a test `Crashed`, ends the run with that error, as if the
/// process had died there.
pub fn run(
    mut engine: Engine,
    lock: RunnerLock,
    hints: Receiver<Vec<RelPath>>,
    options: &RunOptions,
) -> anyhow::Result<ExitReason> {
    let started = Instant::now();
    crate::log::log_line(
        &options.log,
        &format!(
            "brain-sync runner started pid={} state_dir={}",
            std::process::id(),
            lock.state_dir().display()
        ),
    );
    let board = Board::open(lock.state_dir()).inspect_err(|error| {
        crate::log::log_line(
            &options.log,
            &format!("brain-sync runner: opening the status board failed: {error:#}"),
        );
    })?;
    let mut runner = Loop::new(board, options, lock.info().started_ms);
    let result = runner.drive(&mut engine, &hints);
    drop(hints);
    drop(engine);
    let flush = if result.is_ok() {
        runner.reporter.set_phase(Phase::Stopped);
        runner
            .reporter
            .flush(&mut runner.board, Instant::now(), SystemClock.now_ms())
    } else {
        Ok(())
    };
    match &result {
        Ok(reason) => crate::log::log_line(
            &options.log,
            &format!(
                "brain-sync runner stopped reason={reason:?} duration_ms={}",
                started.elapsed().as_millis()
            ),
        ),
        Err(error) => crate::log::log_line(
            &options.log,
            &format!(
                "brain-sync runner stopped with an error after {} ms: {error:#}",
                started.elapsed().as_millis()
            ),
        ),
    }
    drop(lock);
    flush?;
    result
}
