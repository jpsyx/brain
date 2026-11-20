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

use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use rustix::process::{Pid, Signal, kill_process};
use serde::{Deserialize, Serialize};

use crate::clock::{Clock, SystemClock};
use crate::engine::TransferProgress;
use crate::ledger::Board;
use crate::ledger::requests::DONE;
use crate::model::{RelPath, RevisionId, Target};
use crate::runner::{RunnerInfo, owner};

/// How long `ensure_runner` waits for a spawned runner to take the lock.
const START_WAIT: Duration = Duration::from_secs(5);
/// How often `ensure_runner` and `stop_runner` look at the lock.
const LOCK_POLL: Duration = Duration::from_millis(20);
/// How often `wait` reads the request row and the status.
const WAIT_POLL: Duration = Duration::from_millis(100);
/// How long `stop_runner` gives a signal to work.
const SIGNAL_WAIT: Duration = Duration::from_secs(2);
/// How often a frontend lease refreshes its heartbeat.
const HEARTBEAT: Duration = Duration::from_secs(10);
/// The status key a runner sets while it decides to exit.
pub(crate) const EXITING: &str = "exiting";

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

/// Keeps the runner alive while it lives. See [`hold_open`].
pub struct FrontendLease {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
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
/// 5 s for one to take it. A runner that is deciding to exit is waited out,
/// so a request made just before it exits is not left behind.
pub fn ensure_runner(
    state_dir: &Path,
    spawn: &mut dyn FnMut() -> std::io::Result<()>,
) -> anyhow::Result<bool> {
    let board = Board::open(state_dir)?;
    let deadline = Instant::now() + START_WAIT;
    let mut spawned = false;
    loop {
        let alive = owner(state_dir)?.is_some();
        if alive && (spawned || !exiting(&board)?) {
            return Ok(spawned);
        }
        if !alive && !spawned {
            spawn().context("starting the sync runner")?;
            spawned = true;
        }
        if Instant::now() >= deadline {
            bail!("no sync runner took the lock within {START_WAIT:?}");
        }
        thread::sleep(LOCK_POLL);
    }
}

/// Follows request `id` until it is done, it failed, or `timeout` passed,
/// reading it and the status every 100 ms and calling `progress` when the
/// status changed.
pub fn wait(
    state_dir: &Path,
    id: RequestId,
    timeout: Duration,
    progress: &mut dyn FnMut(&Status),
) -> anyhow::Result<RequestOutcome> {
    let board = Board::open(state_dir)?;
    let started = Instant::now();
    let mut last = None;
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

/// Stops the runner: asks with a `Stop` request and waits up to `timeout`
/// for the lock to be free, then sends `SIGTERM`, then `SIGKILL`. Returns
/// at once when no runner is alive.
pub fn stop_runner(state_dir: &Path, timeout: Duration) -> anyhow::Result<()> {
    if owner(state_dir)?.is_none() {
        return Ok(());
    }
    enqueue(state_dir, RequestKind::Stop, &RequestArgs::default())?;
    for (signal, wait) in [
        (None, timeout),
        (Some(Signal::TERM), SIGNAL_WAIT),
        (Some(Signal::KILL), SIGNAL_WAIT),
    ] {
        if let Some(signal) = signal {
            send(state_dir, signal)?;
        }
        if lock_freed(state_dir, wait)? {
            return Ok(());
        }
    }
    bail!("the sync runner of {} did not stop", state_dir.display())
}

/// Keeps the runner alive while the lease lives.
///
/// A `frontends` row for this process, refreshed every 10 s from a thread
/// and deleted when the lease drops. A row older than 30 s counts as dead.
/// One lease per process: the row is keyed by the process ID.
pub fn hold_open(state_dir: &Path) -> anyhow::Result<FrontendLease> {
    let pid = std::process::id();
    Board::open(state_dir)?.heartbeat(pid, SystemClock.now_ms())?;
    let (stop, stopped) = mpsc::channel();
    let dir = state_dir.to_path_buf();
    let thread = thread::Builder::new()
        .name("brain-sync-lease".to_owned())
        .spawn(move || refresh(&dir, pid, &stopped))
        .context("starting the frontend heartbeat")?;
    Ok(FrontendLease {
        stop: Some(stop),
        thread: Some(thread),
    })
}

impl Drop for FrontendLease {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The lease thread. A heartbeat that fails is tried again at the next
/// beat; the runner may exit meanwhile, and the next request starts one.
fn refresh(dir: &Path, pid: u32, stopped: &Receiver<()>) {
    let Ok(board) = Board::open(dir) else {
        return;
    };
    while stopped.recv_timeout(HEARTBEAT) == Err(RecvTimeoutError::Timeout) {
        let _ = board.heartbeat(pid, SystemClock.now_ms());
    }
    let _ = board.remove_frontend(pid);
}

fn exiting(board: &Board) -> anyhow::Result<bool> {
    Ok(board.status_values()?.contains_key(EXITING))
}

/// Polls the lock until it is free or `wait` passed. True when free.
fn lock_freed(state_dir: &Path, wait: Duration) -> anyhow::Result<bool> {
    let deadline = Instant::now() + wait;
    loop {
        if owner(state_dir)?.is_none() {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        thread::sleep(LOCK_POLL);
    }
}

/// Sends `signal` to the process holding the lock, read again just now.
/// Refuses to signal the calling process.
fn send(state_dir: &Path, signal: Signal) -> anyhow::Result<()> {
    let Some(info) = owner(state_dir)? else {
        return Ok(());
    };
    if info.pid == std::process::id() {
        bail!(
            "the sync runner of {} runs in this process and did not stop",
            state_dir.display()
        );
    }
    let pid = i32::try_from(info.pid)
        .ok()
        .and_then(Pid::from_raw)
        .with_context(|| format!("the runner lock names an invalid process {}", info.pid))?;
    match kill_process(pid, signal) {
        Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
        Err(errno) => Err(std::io::Error::from(errno))
            .with_context(|| format!("signalling the sync runner {}", info.pid)),
    }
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
