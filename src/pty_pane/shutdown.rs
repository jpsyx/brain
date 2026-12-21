//! Bounded PTY process-group shutdown with signal escalation.
//!
//! `portable-pty` launches each child via `setsid()`, so the spawned child PID
//! is also the session and process-group leader (`pgid == pid`). Sending only a
//! single `SIGHUP` to the leader PID leaves children that catch/ignore `SIGHUP`
//! running past the shutdown window and allows descendant hooks or helper
//! processes in the same process group to keep writing into the launch bundle
//! after the leader exits.

use std::{
    sync::{Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use nix::{
    errno::Errno,
    sys::signal::{Signal, kill, killpg},
    unistd::Pid,
};
use portable_pty::{ChildKiller, ExitStatus};

use crate::agent::AgentError;

pub(super) type ExitState = (Mutex<Option<ExitStatus>>, Condvar);

const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);
const SIGHUP_GRACE: Duration = Duration::from_millis(400);
const SIGTERM_GRACE: Duration = Duration::from_millis(600);
const SIGKILL_WAIT: Duration = Duration::from_secs(1);
const GROUP_POLL_SLICE: Duration = Duration::from_millis(15);

/// Convert a spawned child PID into a safe positive process-group ID (`> 1`),
/// refusing `0` (our own group) and `1` (init).
pub(super) fn safe_pgid(pid: u32) -> Option<Pid> {
    i32::try_from(pid)
        .ok()
        .filter(|&raw| raw > 1)
        .map(Pid::from_raw)
}

/// Best-effort `SIGHUP` used from `Drop` when a PTY child is still running.
pub(super) fn best_effort_sighup(
    child_pid: Option<u32>,
    killer: Option<&mut Box<dyn ChildKiller + Send + Sync>>,
) {
    if let Some(pgid) = child_pid.and_then(safe_pgid) {
        if killpg(pgid, Signal::SIGHUP) == Err(Errno::ESRCH) {
            let _ = kill(pgid, Signal::SIGHUP);
        }
        return;
    }
    if let Some(killer) = killer {
        let _ = killer.kill();
    }
}

/// Terminate the PTY child and its process group with bounded escalation
/// (`SIGHUP` -> `SIGTERM` -> `SIGKILL`) within the 2-second total budget.
pub(super) fn terminate_and_wait(
    exit_status: Option<&ExitState>,
    child_pid: Option<u32>,
    killer: Option<&mut Box<dyn ChildKiller + Send + Sync>>,
) -> Result<(), AgentError> {
    let Some(exit_status) = exit_status else {
        return Ok(());
    };
    let Some(pgid) = child_pid.and_then(safe_pgid) else {
        return terminate_via_fallback_killer(exit_status, killer);
    };

    for (signal, budget) in [
        (Signal::SIGHUP, SIGHUP_GRACE),
        (Signal::SIGTERM, SIGTERM_GRACE),
        (Signal::SIGKILL, SIGKILL_WAIT),
    ] {
        signal_group_or_leader(pgid, signal, exit_status)?;
        if wait_for_group_drain(exit_status, pgid, budget, signal == Signal::SIGKILL)? {
            return Ok(());
        }
    }

    Err(AgentError::Transport(
        "PTY child remained running after termination".to_owned(),
    ))
}

fn terminate_via_fallback_killer(
    exit_status: &ExitState,
    killer: Option<&mut Box<dyn ChildKiller + Send + Sync>>,
) -> Result<(), AgentError> {
    let killer = killer.ok_or_else(|| {
        crate::logging::log("pty shutdown failed error=terminator unavailable");
        AgentError::Transport("PTY child terminator is unavailable".to_owned())
    })?;
    if let Err(error) = killer.kill() {
        if exit_recorded(exit_status)? {
            return Ok(());
        }
        crate::logging::log(format!("pty shutdown kill failed error={error}"));
        return Err(AgentError::Transport(
            "PTY child termination failed".to_owned(),
        ));
    }
    if wait_for_leader_exit(exit_status, SHUTDOWN_WAIT)? {
        Ok(())
    } else {
        Err(AgentError::Transport(
            "PTY child remained running after termination".to_owned(),
        ))
    }
}

fn signal_group_or_leader(
    pgid: Pid,
    signal: Signal,
    exit_status: &ExitState,
) -> Result<(), AgentError> {
    match killpg(pgid, signal) {
        Ok(()) => Ok(()),
        Err(Errno::ESRCH) => {
            if exit_recorded(exit_status)? {
                return Ok(());
            }
            match kill(pgid, signal) {
                Ok(()) | Err(Errno::ESRCH) => Ok(()),
                Err(error) => {
                    crate::logging::log(format!(
                        "pty shutdown kill failed signal={signal:?} error={error}"
                    ));
                    Err(AgentError::Transport(
                        "PTY child termination failed".to_owned(),
                    ))
                }
            }
        }
        Err(error) => {
            crate::logging::log(format!(
                "pty shutdown killpg failed signal={signal:?} error={error}"
            ));
            Err(AgentError::Transport(
                "PTY child termination failed".to_owned(),
            ))
        }
    }
}

fn exit_recorded(exit_status: &ExitState) -> Result<bool, AgentError> {
    exit_status
        .0
        .lock()
        .map(|slot| slot.is_some())
        .map_err(|_| AgentError::Transport("PTY exit state is unavailable".to_owned()))
}

// The condition-variable wait consumes and returns the same guard, so it
// cannot be dropped between the lock and bounded wait as Clippy suggests.
#[allow(clippy::significant_drop_tightening)]
fn wait_for_leader_exit(exit_status: &ExitState, timeout: Duration) -> Result<bool, AgentError> {
    let (slot, exited) = exit_status;
    let waiting_status = slot
        .lock()
        .map_err(|_| AgentError::Transport("PTY exit state is unavailable".to_owned()))?;
    let (confirmed_status, _) = exited
        .wait_timeout_while(waiting_status, timeout, |status| status.is_none())
        .map_err(|_| AgentError::Transport("PTY exit state is unavailable".to_owned()))?;
    let done = confirmed_status.is_some();
    drop(confirmed_status);
    Ok(done)
}

fn process_group_alive(pgid: Pid) -> bool {
    matches!(killpg(pgid, None), Ok(()) | Err(Errno::EPERM))
}

fn wait_for_group_drain(
    exit_status: &ExitState,
    pgid: Pid,
    budget: Duration,
    repeat_sigkill: bool,
) -> Result<bool, AgentError> {
    let deadline = Instant::now() + budget;
    if !wait_for_leader_exit(exit_status, budget)? {
        return Ok(false);
    }
    while process_group_alive(pgid) {
        if repeat_sigkill {
            let _ = killpg(pgid, Signal::SIGKILL);
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(false);
        }
        thread::sleep(GROUP_POLL_SLICE.min(deadline.saturating_duration_since(now)));
    }
    Ok(true)
}
