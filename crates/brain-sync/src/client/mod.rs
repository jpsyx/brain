//! What any process does to the runner (plan unit M4.2, contract 5.10,
//! design 4.7).
//!
//! Write a durable request row, make sure a runner is alive, follow a
//! request, stop the runner, and keep it alive while a frontend is open.
//! There is no socket and no control protocol: clients write rows and read
//! rows. [`status`] reads what the runner is doing without starting one.
//!
//! Client functions open the ledger with its schema applied but bind no
//! identity. They never start an engine and never touch the remote.

mod lease;
mod stop;

pub use crate::ledger::{AttemptDetail, AttemptRow, Phase, Status};
pub use lease::{FrontendLease, hold_open, hold_open_with_log};
pub use stop::stop_runner;

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use crate::clock::{Clock, SystemClock};
use crate::conflicts::Conflict;
use crate::ledger::requests::DONE;
use crate::ledger::{self, Board};
use crate::model::{RelPath, ReplicaId, RevisionId, Target};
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
    /// `Restore`, `Dismiss`: the winner the choice was made against (M5
    /// review). When given, the runner refuses the request if the conflict
    /// closed or its winner changed since. Optional on the wire, for a
    /// client that names only a revision.
    pub winner: Option<RevisionId>,
    /// `Restore`, `Dismiss`: every loser listed when the choice was made
    /// (M7.6). When given, the runner refuses the request if the conflict's
    /// losers are another set now, so a version that arrived after the
    /// review is never observed unseen. Optional on the wire like `winner`:
    /// a runner that predates it ignores it, and a request without it is
    /// checked against its winner only.
    pub losers: Option<Vec<RevisionId>>,
    /// `Restore`, `Dismiss` of a `Row`: the revision of every candidate of
    /// the row's fields listed when the choice was made (M7.6 review), since
    /// a choice on a row observes them all. Refused like `losers` when they
    /// are another set now; optional and ignored by an older runner the same
    /// way.
    pub field_candidates: Option<Vec<RevisionId>>,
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
    wait_starting(state_dir, id, timeout, &|| false, progress)
}

/// [`wait`] for a caller that may know a runner is on its way (M5.10).
///
/// The 5 s without a runner count only while `starting` says none is. A
/// runner process can take longer than that to reach the lock on a loaded
/// machine.
pub fn wait_starting(
    state_dir: &Path,
    id: RequestId,
    timeout: Duration,
    starting: &dyn Fn() -> bool,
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
        let status = board.status(owner(state_dir)?)?;
        if status.runner.is_some() || starting() {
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

/// True when a runner holds the lock and has marked itself exiting (M5.1).
///
/// A process that finds a runner exiting starts another one, which waits
/// for the lock: a request made after the exiting runner's last look would
/// otherwise wait for the next client.
pub fn runner_exiting(state_dir: &Path) -> anyhow::Result<bool> {
    let Some(info) = owner(state_dir)? else {
        return Ok(false);
    };
    exiting(&Board::open(state_dir)?, &info)
}

/// True when the runner `info` names marked itself exiting.
fn exiting(board: &Board, info: &RunnerInfo) -> anyhow::Result<bool> {
    let mark = exiting_mark(info.pid, info.started_ms);
    Ok(board.status_values()?.get(EXITING) == Some(&mark))
}

/// The workspace's sync status (plan unit M4.3).
///
/// Reads the ledger read-only: it never creates a file, takes the election
/// lock only for `owner`'s shared probe, and never starts a runner. A
/// missing ledger gives `prepared: false`. The phase is `Stopped` when no
/// process holds the lock, whatever the rows say.
pub fn status(state_dir: &Path) -> anyhow::Result<Status> {
    let runner = owner(state_dir)?;
    ledger::status::read_only(state_dir, runner)
}

/// The runner's kept `attempts` rows, oldest first, read-only (M7.1).
/// Creates nothing and starts no runner.
pub fn attempts(state_dir: &Path) -> anyhow::Result<Vec<AttemptRow>> {
    ledger::status::read_attempts(state_dir)
}

/// What the pass that served request `id` did (M5.7). `None` while it
/// waits, and for a request served without a pass of its own. Unlike
/// `Status::last_pass`, a later pass does not change it.
///
/// # Errors
///
/// When the ledger cannot be read or the stored counts cannot be parsed.
pub fn served_counts(
    state_dir: &Path,
    id: RequestId,
) -> anyhow::Result<Option<crate::runner::PassCounts>> {
    let board = Board::open(state_dir)?;
    let counts = board.request(id.0)?.and_then(|row| row.counts);
    Ok(counts.as_deref().map(serde_json::from_str).transpose()?)
}

/// The open conflicts, as `Engine::conflicts` lists them, and the replica
/// that reads them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConflictList {
    /// This ledger's replica, to tell this Mac's versions from others'.
    /// `None` when no engine has bound the ledger yet.
    pub replica: Option<ReplicaId>,
    pub conflicts: Vec<Conflict>,
}

/// The workspace's open conflicts (plan unit M5.3).
///
/// Reads the ledger read-only, like [`status`]: it creates nothing, binds
/// nothing and starts no runner. Restoring and dismissing are requests the
/// runner serves, so only one process writes revisions.
pub fn conflicts(state_dir: &Path) -> anyhow::Result<ConflictList> {
    let Some(ledger) = ledger::Ledger::open_read_only(state_dir)? else {
        return Ok(ConflictList::default());
    };
    Ok(ConflictList {
        replica: Some(ledger.replica()),
        conflicts: crate::conflicts::list(&ledger)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::try_lock;

    #[test]
    fn runner_exiting_needs_a_live_runner_with_its_own_mark() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path();
        assert!(!runner_exiting(state).unwrap(), "no runner");

        let lock = try_lock(state, "test").unwrap().expect("the lock");
        let mut board = Board::open(state).unwrap();
        assert!(!runner_exiting(state).unwrap(), "not marked");

        let foreign = exiting_mark(lock.info().pid, lock.info().started_ms - 1);
        board.report(&[(EXITING, Some(foreign))], None, 0).unwrap();
        assert!(!runner_exiting(state).unwrap(), "another runner's mark");

        let own = exiting_mark(lock.info().pid, lock.info().started_ms);
        board.report(&[(EXITING, Some(own))], None, 0).unwrap();
        assert!(runner_exiting(state).unwrap());

        drop(lock);
        assert!(!runner_exiting(state).unwrap(), "the runner is gone");
    }
}
