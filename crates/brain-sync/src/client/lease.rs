//! Frontend leases (plan unit M4.2): a process keeps the runner alive while
//! it holds one.
//!
//! Each process has one `frontends` row per state directory, keyed by its
//! process ID. Leases in the same process share it: a count per state
//! directory decides when the last one drops and the row goes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::Context;

use crate::clock::{Clock, SystemClock};
use crate::ledger::Board;

/// How often a lease refreshes its heartbeat.
const HEARTBEAT: Duration = Duration::from_secs(10);

/// Live leases of this process, per state directory.
static LEASES: Mutex<BTreeMap<PathBuf, usize>> = Mutex::new(BTreeMap::new());

/// Keeps the runner alive while it lives. See [`hold_open`].
pub struct FrontendLease {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

/// Keeps the runner alive while the lease lives.
///
/// A `frontends` row for this process, refreshed every 10 s from a thread
/// and deleted when the last lease of this process on `state_dir` drops. A
/// row older than 30 s counts as dead.
pub fn hold_open(state_dir: &Path) -> anyhow::Result<FrontendLease> {
    hold_open_with_log(state_dir, &crate::log::noop_sink())
}

/// [`hold_open`], recording heartbeat failures through `log`.
pub fn hold_open_with_log(
    state_dir: &Path,
    log: &crate::log::LogSink,
) -> anyhow::Result<FrontendLease> {
    let pid = std::process::id();
    let board = Board::open(state_dir)?;
    let dir = key(state_dir);
    {
        let mut leases = LEASES.lock().unwrap_or_else(PoisonError::into_inner);
        board.heartbeat(pid, SystemClock.now_ms())?;
        *leases.entry(dir.clone()).or_default() += 1;
    }
    let (stop, stopped) = mpsc::channel();
    let thread_log = std::sync::Arc::clone(log);
    let thread = thread::Builder::new()
        .name("brain-sync-lease".to_owned())
        .spawn({
            let dir = dir.clone();
            move || refresh(&dir, pid, &stopped, &thread_log)
        })
        .inspect_err(|error| {
            crate::log::log_line(
                log,
                &format!("brain-sync client lease: starting the heartbeat thread failed: {error}"),
            );
            release(&dir, pid, log);
        })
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
fn refresh(dir: &Path, pid: u32, stopped: &Receiver<()>, log: &crate::log::LogSink) {
    let mut board = match Board::open(dir) {
        Ok(board) => Some(board),
        Err(error) => {
            crate::log::log_line(
                log,
                &format!(
                    "brain-sync client lease: opening {} for the heartbeat failed: {error:#}",
                    dir.display()
                ),
            );
            None
        }
    };
    let mut failing = false;
    while stopped.recv_timeout(HEARTBEAT) == Err(RecvTimeoutError::Timeout) {
        let failed = beat(&mut board, dir, pid, log);
        if failed && !failing {
            crate::log::log_line(
                log,
                "brain-sync client lease: the heartbeat is failing; the runner may exit until it recovers",
            );
        }
        if !failed && failing {
            crate::log::log_line(log, "brain-sync client lease: the heartbeat recovered");
        }
        failing = failed;
    }
    release(dir, pid, log);
}

/// One heartbeat. Opens the ledger when it is not open, and drops a
/// connection whose heartbeat failed, so the next beat opens it again.
/// True when this beat failed.
fn beat(board: &mut Option<Board>, dir: &Path, pid: u32, log: &crate::log::LogSink) -> bool {
    if board.is_none() {
        match Board::open(dir) {
            Ok(open) => *board = Some(open),
            Err(error) => {
                crate::log::log_line(
                    log,
                    &format!(
                        "brain-sync client lease: reopening {} for the heartbeat failed: {error:#}",
                        dir.display()
                    ),
                );
                return true;
            }
        }
    }
    let failed = board
        .as_ref()
        .is_some_and(|open| open.heartbeat(pid, SystemClock.now_ms()).is_err());
    if failed {
        *board = None;
    }
    failed
}

/// One lease of this process on `dir` ended: the last one removes the row.
fn release(dir: &Path, pid: u32, log: &crate::log::LogSink) {
    let mut leases = LEASES.lock().unwrap_or_else(PoisonError::into_inner);
    let left = leases.get_mut(dir).map_or(0, |count| {
        *count = count.saturating_sub(1);
        *count
    });
    if left == 0 {
        // Under the count's lock, so a lease taken meanwhile keeps its row.
        match Board::open(dir) {
            Ok(board) => {
                if let Err(error) = board.remove_frontend(pid) {
                    crate::log::log_line(
                        log,
                        &format!(
                            "brain-sync client lease: removing the frontend row failed: {error:#}"
                        ),
                    );
                }
            }
            Err(error) => crate::log::log_line(
                log,
                &format!(
                    "brain-sync client lease: opening {} to remove the frontend row failed: {error:#}",
                    dir.display()
                ),
            ),
        }
        leases.remove(dir);
    }
}

/// The lease count's key: the state directory, canonical when it can be.
fn key(state_dir: &Path) -> PathBuf {
    std::fs::canonicalize(state_dir).unwrap_or_else(|_| state_dir.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_beat_opens_the_ledger_it_could_not_open_before() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        std::fs::write(&state, "a file where the state directory goes").unwrap();
        let mut board = None;

        beat(&mut board, &state, 7, &crate::log::noop_sink());
        assert!(board.is_none());

        std::fs::remove_file(&state).unwrap();
        beat(&mut board, &state, 7, &crate::log::noop_sink());
        assert!(board.is_some());
        assert_eq!(Board::open(&state).unwrap().live_frontends(0).unwrap(), 1);
    }
}
