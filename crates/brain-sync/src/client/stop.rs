//! Stopping the runner (plan unit M4.2): a `Stop` request for the runner
//! holding the lock, then `SIGTERM`, then `SIGKILL`, each sent only while
//! that same runner still holds it.

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use rustix::process::{Pid, Signal, kill_process};

use super::{LOCK_POLL, RequestArgs, RequestKind, enqueue};
use crate::runner::{RunnerInfo, owner};

/// How long `stop_runner` gives a signal to work.
const SIGNAL_WAIT: Duration = Duration::from_secs(2);

/// Stops the runner holding the lock: asks with a `Stop` request naming it
/// and waits up to `timeout` for it to let go, then sends it `SIGTERM`, then
/// `SIGKILL`.
///
/// Returns at once when no runner is alive, and once the runner it asked is
/// gone, even if a newer one took the lock since. A signal goes only to the
/// process the lock file still names with the same start time.
pub fn stop_runner(state_dir: &Path, timeout: Duration) -> anyhow::Result<()> {
    let Some(target) = owner(state_dir)? else {
        return Ok(());
    };
    let args = RequestArgs {
        runner: Some(target.started_ms),
        ..RequestArgs::default()
    };
    enqueue(state_dir, RequestKind::Stop, &args)?;
    for (signal, wait) in [
        (None, timeout),
        (Some(Signal::TERM), SIGNAL_WAIT),
        (Some(Signal::KILL), SIGNAL_WAIT),
    ] {
        if let Some(signal) = signal {
            send(state_dir, &target, signal)?;
        }
        if gone(state_dir, &target, wait)? {
            return Ok(());
        }
    }
    bail!("the sync runner of {} did not stop", state_dir.display())
}

/// Polls the lock until `target` no longer holds it or `wait` passed.
fn gone(state_dir: &Path, target: &RunnerInfo, wait: Duration) -> anyhow::Result<bool> {
    let deadline = Instant::now() + wait;
    loop {
        if owner(state_dir)?.as_ref() != Some(target) {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        thread::sleep(LOCK_POLL);
    }
}

/// Sends `signal` to `target` when the lock, read again just now, still
/// names it. Refuses to signal the calling process.
fn send(state_dir: &Path, target: &RunnerInfo, signal: Signal) -> anyhow::Result<()> {
    if owner(state_dir)?.as_ref() != Some(target) {
        return Ok(());
    }
    if target.pid == std::process::id() {
        bail!(
            "the sync runner of {} runs in this process and did not stop",
            state_dir.display()
        );
    }
    let pid = i32::try_from(target.pid)
        .ok()
        .and_then(Pid::from_raw)
        .with_context(|| format!("the runner lock names an invalid process {}", target.pid))?;
    match kill_process(pid, signal) {
        Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
        Err(errno) => Err(std::io::Error::from(errno))
            .with_context(|| format!("signalling the sync runner {}", target.pid)),
    }
}
