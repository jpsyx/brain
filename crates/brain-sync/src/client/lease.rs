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
    let pid = std::process::id();
    let board = Board::open(state_dir)?;
    let dir = key(state_dir);
    {
        let mut leases = LEASES.lock().unwrap_or_else(PoisonError::into_inner);
        board.heartbeat(pid, SystemClock.now_ms())?;
        *leases.entry(dir.clone()).or_default() += 1;
    }
    let (stop, stopped) = mpsc::channel();
    let thread = thread::Builder::new()
        .name("brain-sync-lease".to_owned())
        .spawn({
            let dir = dir.clone();
            move || refresh(&dir, pid, &stopped)
        })
        .inspect_err(|_| release(&dir, pid))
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
    let mut board = Board::open(dir).ok();
    while stopped.recv_timeout(HEARTBEAT) == Err(RecvTimeoutError::Timeout) {
        beat(&mut board, dir, pid);
    }
    release(dir, pid);
}

/// One heartbeat. Opens the ledger when it is not open, and drops a
/// connection whose heartbeat failed, so the next beat opens it again.
fn beat(board: &mut Option<Board>, dir: &Path, pid: u32) {
    if board.is_none() {
        *board = Board::open(dir).ok();
    }
    if board
        .as_ref()
        .is_some_and(|open| open.heartbeat(pid, SystemClock.now_ms()).is_err())
    {
        *board = None;
    }
}

/// One lease of this process on `dir` ended: the last one removes the row.
fn release(dir: &Path, pid: u32) {
    let mut leases = LEASES.lock().unwrap_or_else(PoisonError::into_inner);
    let left = leases.get_mut(dir).map_or(0, |count| {
        *count = count.saturating_sub(1);
        *count
    });
    if left == 0 {
        // Under the count's lock, so a lease taken meanwhile keeps its row.
        if let Ok(board) = Board::open(dir) {
            let _ = board.remove_frontend(pid);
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

        beat(&mut board, &state, 7);
        assert!(board.is_none());

        std::fs::remove_file(&state).unwrap();
        beat(&mut board, &state, 7);
        assert!(board.is_some());
        assert_eq!(Board::open(&state).unwrap().live_frontends(0).unwrap(), 1);
    }
}
