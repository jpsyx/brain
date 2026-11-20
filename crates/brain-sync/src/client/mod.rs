//! What any process does to the runner (plan unit M4.2, contract 5.10,
//! design 4.7).
//!
//! Write a durable request row, make sure a runner is alive, follow a
//! request, stop the runner, and keep it alive while a frontend is open.
//! There is no socket and no control protocol: clients write rows and read
//! rows.
//!
//! Client functions open the ledger with its schema applied but bind no
//! identity. They never start an engine and never touch the remote.

mod lease;
mod stop;

pub use lease::{FrontendLease, hold_open};
pub use stop::stop_runner;

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use crate::clock::{Clock, SystemClock};
use crate::engine::TransferProgress;
use crate::ledger::Board;
use crate::ledger::requests::DONE;
use crate::model::{RelPath, RevisionId, Target};
use crate::runner::{RunnerInfo, owner};

/// How long `ensure_runner` waits for an exiting runner to leave, and then
/// for a spawned runner to take the lock; and how long `wait` follows a
/// request no runner is alive to serve.
const START_WAIT: Duration = Duration::from_secs(5);
/// How often `ensure_runner` and `stop_runner` look at the lock.
const LOCK_POLL: Duration = Duration::from_millis(20);
/// How often `wait` reads the request row and the status.
const WAIT_POLL: Duration = Duration::from_millis(100);
/// The status key a runner sets, to its [`exiting_mark`], while it exits.
pub(crate) const EXITING: &str = "exiting";

/// What a runner writes into `status.exiting`: its process ID and start
/// time, so a client honours it only for the runner holding the lock.
pub(crate) fn exiting_mark(pid: u32, started_ms: i64) -> String {
    format!("{pid}:{started_ms}")
}

/// What a request asks the runner to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestKind {
    /// Reconcile capture, publish, discover and materialize.
    Sync,
    /// Capture the hinted paths, or reconcile when none are given, and publish.
    Publish,
    /// Discover and materialize.
    Discover,
    /// Reconcile capture and publish.
    Reconcile,
    /// As `Sync`, plus the remote check M5.2 defines.
    Repair,
    /// `Engine::restore` of `target` and `revision`.
    Restore,
    /// `Engine::dismiss` of `target`.
    Dismiss,
    /// Stop the runner.
    Stop,
}

impl RequestKind {
    const ALL: [Self; 8] = [
        Self::Sync,
        Self::Publish,
        Self::Discover,
        Self::Reconcile,
        Self::Repair,
        Self::Restore,
        Self::Dismiss,
        Self::Stop,
    ];

    /// The `kind` column's text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::Publish => "publish",
            Self::Discover => "discover",
            Self::Reconcile => "reconcile",
            Self::Repair => "repair",
            Self::Restore => "restore",
            Self::Dismiss => "dismiss",
            Self::Stop => "stop",
        }
    }

    /// The kind a `kind` column names, or `None` for an unknown one.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

/// A request's arguments, stored as the `args` column's JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestArgs {
    /// Paths to capture: hints for the pass that serves the request.
    pub paths: Vec<RelPath>,
    /// Release the tombstones the delete guard holds back.
    pub confirm_deletes: bool,
    /// `Restore`, `Dismiss`.
    pub target: Option<Target>,
    /// `Restore`.
    pub revision: Option<RevisionId>,
    /// `Stop`: the start time (`RunnerInfo::started_ms`) of the runner it is
    /// meant for. Another runner marks it done and keeps going. `None`
    /// stops whichever runner reads it.
    pub runner: Option<i64>,
}

/// A request row's id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestId(pub i64);

/// How `wait` ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestOutcome {
    Done,
    /// A pass covering the request failed, or the request cannot be served.
    /// The runner keeps retrying the first kind.
    Failed(String),
    TimedOut,
}

/// What `wait` reports to its progress callback. M4.3 widens it into the
/// full status model.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// The process holding the election lock.
    pub runner: Option<RunnerInfo>,
    /// The phase the runner last wrote, or `stopped` when no process holds
    /// the lock.
    pub phase: String,
    /// The error of the last failed step, while the runner backs off.
    pub error: Option<String>,
    pub transfers: Vec<TransferProgress>,
}

/// Inserts one request row.
pub fn enqueue(
    state_dir: &Path,
    kind: RequestKind,
    args: &RequestArgs,
) -> anyhow::Result<RequestId> {
    let board = Board::open(state_dir)?;
    let args = serde_json::to_string(args)?;
    Ok(RequestId(board.insert_request(
        kind.as_str(),
        &args,
        SystemClock.now_ms(),
    )?))
}

/// Makes sure a runner is alive. True when this call spawned it.
///
/// When no process holds the election lock, calls `spawn` and waits up to
/// 5 s for one to take it. A runner that marked itself exiting is waited
/// out first (up to 5 s), so a request made just before it exits is not
/// left behind.
pub fn ensure_runner(
    state_dir: &Path,
    spawn: &mut dyn FnMut() -> std::io::Result<()>,
) -> anyhow::Result<bool> {
    let board = Board::open(state_dir)?;
    let mut deadline = Instant::now() + START_WAIT;
    let mut spawned = false;
    loop {
        match owner(state_dir)? {
            Some(info) if spawned || !exiting(&board, &info)? => return Ok(spawned),
            None if !spawned => {
                spawn().context("starting the sync runner")?;
                spawned = true;
                deadline = Instant::now() + START_WAIT;
                continue;
            }
            _ => {}
        }
        if Instant::now() >= deadline {
            bail!("no sync runner took the lock within {START_WAIT:?}");
        }
        thread::sleep(LOCK_POLL);
    }
}

/// Follows request `id` until it is done, it failed, or `timeout` passed.
///
/// Reads it and the status every 100 ms and calls `progress` when the
/// status changed. When no runner holds the lock for 5 s while the request
/// waits, it fails: nobody would serve it.
pub fn wait(
    state_dir: &Path,
    id: RequestId,
    timeout: Duration,
    progress: &mut dyn FnMut(&Status),
) -> anyhow::Result<RequestOutcome> {
    let board = Board::open(state_dir)?;
    let started = Instant::now();
    let mut last = None;
    let mut orphaned: Option<Instant> = None;
    loop {
        let row = board
            .request(id.0)?
            .with_context(|| format!("there is no sync request {}", id.0))?;
        match (row.done, row.outcome) {
            (Some(_), None) => return Ok(RequestOutcome::Done),
            (Some(_), Some(outcome)) if outcome == DONE => return Ok(RequestOutcome::Done),
            (_, Some(error)) => return Ok(RequestOutcome::Failed(error)),
            (None, None) => {}
        }
        let status = read_status(&board, state_dir)?;
        if status.runner.is_some() {
            orphaned = None;
        } else if orphaned.get_or_insert_with(Instant::now).elapsed() >= START_WAIT {
            return Ok(RequestOutcome::Failed(format!(
                "no sync runner is alive to serve request {}",
                id.0
            )));
        }
        if last.as_ref() != Some(&status) {
            progress(&status);
            last = Some(status);
        }
        let waited = started.elapsed();
        if waited >= timeout {
            return Ok(RequestOutcome::TimedOut);
        }
        thread::sleep(WAIT_POLL.min(timeout.saturating_sub(waited)));
    }
}

/// True when the runner `info` names marked itself exiting.
fn exiting(board: &Board, info: &RunnerInfo) -> anyhow::Result<bool> {
    let mark = exiting_mark(info.pid, info.started_ms);
    Ok(board.status_values()?.get(EXITING) == Some(&mark))
}

/// The runner's status as a client sees it.
pub(crate) fn read_status(board: &Board, state_dir: &Path) -> anyhow::Result<Status> {
    let Some(runner) = owner(state_dir)? else {
        return Ok(Status {
            phase: "stopped".to_owned(),
            ..Status::default()
        });
    };
    let mut values = board.status_values()?;
    Ok(Status {
        runner: Some(runner),
        phase: values.remove("phase").unwrap_or_else(|| "idle".to_owned()),
        error: values.remove("error"),
        transfers: board.transfers()?,
    })
}
