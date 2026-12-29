//! Bounded PTY process-group shutdown with signal escalation and leader pinning.
//!
//! `portable-pty` launches each child via `setsid()` in `pre_exec` (which
//! completes before `spawn_command` returns), so the spawned child PID is
//! permanently the session and process-group leader (`pgid == pid`).
//!
//! Keeping the leader process unreaped as a zombie until `shutdown()` drains
//! the process group (or `Drop` finishes signaling) pins BOTH its PID and its
//! PGID in the kernel so the OS cannot recycle them while descendants are being
//! signaled and drained.

pub(super) use super::observer::ObserverError;

use std::{
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use anyhow::Context as _;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
use nix::sys::wait::WaitStatus;
use nix::{
    errno::Errno,
    sys::signal::{Signal, killpg},
    unistd::Pid,
};
use portable_pty::{Child, ChildKiller, ExitStatus};

use crate::agent::AgentError;

/// Observed exit result of the PTY session leader, recorded before reaping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LeaderExit {
    pub(super) exit_code: u32,
    pub(super) success: bool,
}

impl From<ExitStatus> for LeaderExit {
    fn from(status: ExitStatus) -> Self {
        Self {
            exit_code: status.exit_code(),
            success: status.success(),
        }
    }
}

pub(super) type ExitState = (Mutex<Option<LeaderExit>>, Condvar);

/// Shared handoff slot between `PtyPane::drop` and the running non-reaping
/// leader-exit observer thread.
///
/// When `Drop`'s bounded `try_wait()` grace (`DROP_REAP_GRACE`) expires while
/// the leader is still running, `Drop` moves `child` here so the already-running
/// observer reaps it immediately after `kevent`/`waitid` returns.
#[derive(Default)]
pub(super) struct ReapHandoff {
    observer_exited: bool,
    pending_child: Option<Box<dyn Child + Send + Sync>>,
}

pub(super) type ReapHandoffSlot = Arc<Mutex<ReapHandoff>>;

const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);
const SIGHUP_GRACE: Duration = Duration::from_millis(400);
const SIGTERM_GRACE: Duration = Duration::from_millis(600);
const SIGKILL_WAIT: Duration = Duration::from_secs(1);
const GROUP_POLL_SLICE: Duration = Duration::from_millis(15);
const DROP_REAP_GRACE: Duration = Duration::from_millis(50);
const DROP_REAP_SLICE: Duration = Duration::from_millis(5);

pub(super) const DEFAULT_SHUTDOWN_STAGES: [(Signal, Duration); 3] = [
    (Signal::SIGHUP, SIGHUP_GRACE),
    (Signal::SIGTERM, SIGTERM_GRACE),
    (Signal::SIGKILL, SIGKILL_WAIT),
];

/// Outcome of attaching the non-reaping leader-exit observer at spawn time.
pub(super) enum ObserverOutcome {
    /// Leader remains unreaped in `PtyPane::child`, pinning PID and PGID in the kernel.
    Pinned {
        pgid: Pid,
        reap_handoff: Option<ReapHandoffSlot>,
    },
    /// Fast-exit race where the leader had already exited with zero live group
    /// members before observer attach; the leader has been reaped and the group
    /// is already drained.
    #[cfg_attr(
        not(any(
            target_os = "macos",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )),
        allow(dead_code)
    )]
    AlreadyDrainedAndReaped,
}

/// Convert a spawned child PID into a safe positive process-group ID (`> 1`),
/// refusing `0` (our own group) and `1` (init).
pub(super) fn safe_pgid(pid: u32) -> Option<Pid> {
    i32::try_from(pid)
        .ok()
        .filter(|&raw| raw > 1)
        .map(Pid::from_raw)
}

/// Record leader exit status BEFORE emitting any log line so callers and
/// teardown paths observe exit immediately without waiting on log I/O.
pub(super) fn record_leader_exit(exit_status: &ExitState, exit: LeaderExit) {
    let (slot, exited) = exit_status;
    let recorded = slot.lock().is_ok_and(|mut guard| {
        *guard = Some(exit);
        exited.notify_all();
        true
    });
    if recorded {
        crate::logging::log(format!(
            "pty child exited exit_code={} success={}",
            exit.exit_code, exit.success
        ));
    } else {
        crate::logging::log("pty child exit state lock unavailable");
    }
}

/// Ensure `exit_status` records a leader exit (or upgrades an imprecise fast-exit
/// fallback once `child.wait()` yields the exact kernel status).
pub(super) fn ensure_leader_exit_recorded(exit_status: &ExitState, exit: LeaderExit) {
    let (slot, exited) = exit_status;
    if let Ok(mut guard) = slot.lock() {
        *guard = Some(exit);
        exited.notify_all();
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
fn leader_exit_from_wait_status(status: WaitStatus) -> LeaderExit {
    match status {
        WaitStatus::Exited(_, code) => LeaderExit {
            exit_code: u32::try_from(code).unwrap_or(1),
            success: code == 0,
        },
        WaitStatus::Signaled(_, signal, _) => LeaderExit {
            exit_code: 128_u32.saturating_add(u32::try_from(signal as i32).unwrap_or(1)),
            success: false,
        },
        _ => LeaderExit {
            exit_code: 1,
            success: false,
        },
    }
}

fn reap_handed_off_child(child: &mut dyn Child, exit_status: Option<&ExitState>) {
    match child.wait() {
        Ok(status) => {
            if let Some(state) = exit_status {
                ensure_leader_exit_recorded(state, LeaderExit::from(status));
            }
        }
        Err(error) => {
            crate::logging::log(format!("pty async drop reap error={error}"));
        }
    }
}

/// Mark the leader-exit observer as exited and reap any `child` handed off by
/// `PtyPane::drop` before the observer finished.
pub(super) fn finish_observer_and_reap_handoff(
    reap_handoff: &Mutex<ReapHandoff>,
    exit_status: &ExitState,
) {
    let handed_off_child = {
        let mut state = reap_handoff
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.observer_exited = true;
        state.pending_child.take()
    };
    if let Some(mut child) = handed_off_child {
        reap_handed_off_child(child.as_mut(), Some(exit_status));
    }
}

fn spawn_fallback_reaper(
    mut child: Box<dyn Child + Send + Sync>,
    exit_status: Option<Arc<ExitState>>,
) {
    let spawn_result = thread::Builder::new()
        .name("pty-drop-reaper".to_owned())
        .spawn(move || {
            reap_handed_off_child(child.as_mut(), exit_status.as_deref());
        });
    if let Err(error) = spawn_result {
        crate::logging::log(format!(
            "pty drop fallback reaper spawn failed error={error}"
        ));
    }
}

/// Attach a non-reaping leader-exit observer so `exit_status` updates as soon
/// as the leader exits while the leader remains an unreaped zombie pinning its
/// PID and PGID in the kernel until `shutdown()` or `Drop`.
#[cfg(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
pub(super) fn start_leader_exit_observer(
    pgid: Pid,
    exit_status: Arc<ExitState>,
    child: &mut Box<dyn Child + Send + Sync>,
) -> Result<ObserverOutcome, ObserverError> {
    use nix::sys::event::{EventFilter, EventFlag, FilterFlag, KEvent, Kqueue};

    let kq = Kqueue::new().context("create kqueue for PTY leader observer")?;
    let ident = usize::try_from(pgid.as_raw()).context("invalid PTY leader pid")?;
    #[cfg(target_os = "macos")]
    let fflags = FilterFlag::NOTE_EXIT | FilterFlag::NOTE_EXITSTATUS;
    #[cfg(not(target_os = "macos"))]
    let fflags = FilterFlag::NOTE_EXIT;

    let change = KEvent::new(
        ident,
        EventFilter::EVFILT_PROC,
        EventFlag::EV_ADD | EventFlag::EV_ONESHOT,
        fflags,
        0,
        0,
    );
    let zero_timeout = nix::libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let mut events = [change];
    let ready = loop {
        match kq.kevent(&[change], &mut events, Some(zero_timeout)) {
            Ok(n) => break Ok(n),
            Err(Errno::EINTR) => {}
            Err(err) => break Err(err),
        }
    };

    match ready {
        Ok(0) => {
            let reap_handoff = Arc::new(Mutex::new(ReapHandoff::default()));
            let observer_handoff = Arc::clone(&reap_handoff);
            thread::Builder::new()
                .name("pty-leader-observer".to_owned())
                .spawn(move || {
                    let mut out = [change];
                    loop {
                        match kq.kevent(&[], &mut out, None) {
                            Ok(0) | Err(Errno::EINTR) => {}
                            Ok(_) => {
                                let exit = decode_kevent_exit(pgid, &out[0]);
                                record_leader_exit(&exit_status, exit);
                                break;
                            }
                            Err(error) => {
                                crate::logging::log(format!(
                                    "pty leader kqueue wait error={error}"
                                ));
                                break;
                            }
                        }
                    }
                    finish_observer_and_reap_handoff(&observer_handoff, &exit_status);
                })
                .context("spawn PTY leader observer thread")?;
            Ok(ObserverOutcome::Pinned {
                pgid,
                reap_handoff: Some(reap_handoff),
            })
        }
        Ok(_) => {
            let ev = &events[0];
            if ev.flags().contains(EventFlag::EV_ERROR) {
                if ev.data() == Errno::ESRCH as isize {
                    return handle_fast_exit_before_attach(pgid, &exit_status, child);
                }
                return Err(anyhow::anyhow!(
                    "kqueue EVFILT_PROC attach failed errno={}",
                    ev.data()
                )
                .into());
            }
            let exit = decode_kevent_exit(pgid, ev);
            record_leader_exit(&exit_status, exit);
            Ok(ObserverOutcome::Pinned {
                pgid,
                reap_handoff: None,
            })
        }
        Err(Errno::ESRCH) => handle_fast_exit_before_attach(pgid, &exit_status, child),
        Err(error) => {
            Err(anyhow::anyhow!("kqueue EVFILT_PROC registration failed: {error}").into())
        }
    }
}

#[cfg(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
fn decode_kevent_exit(pgid: Pid, event: &nix::sys::event::KEvent) -> LeaderExit {
    #[cfg(target_os = "macos")]
    {
        i32::try_from(event.data())
            .ok()
            .and_then(|raw| WaitStatus::from_raw(pgid, raw).ok())
            .map_or(
                LeaderExit {
                    exit_code: 1,
                    success: false,
                },
                leader_exit_from_wait_status,
            )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (pgid, event);
        LeaderExit {
            exit_code: 0,
            success: true,
        }
    }
}

#[cfg(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
fn handle_fast_exit_before_attach(
    pgid: Pid,
    exit_status: &ExitState,
    child: &mut Box<dyn Child + Send + Sync>,
) -> Result<ObserverOutcome, ObserverError> {
    if !process_group_has_live_members(pgid) {
        // Leader is already a zombie and ZERO live descendants remain in pgid:
        // reaping immediately recovers exact exit status with zero reuse risk.
        let status = child.wait().map_err(|error| {
            ObserverError::Drained(anyhow::anyhow!("reap fast-exited PTY child: {error}"))
        })?;
        record_leader_exit(exit_status, LeaderExit::from(status));
        return Ok(ObserverOutcome::AlreadyDrainedAndReaped);
    }
    // Descendants are still live in pgid: keep the leader unreaped to pin
    // PID/PGID until shutdown() drains the process group and reaps it.
    record_leader_exit(
        exit_status,
        LeaderExit {
            exit_code: 1,
            success: false,
        },
    );
    Ok(ObserverOutcome::Pinned {
        pgid,
        reap_handoff: None,
    })
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) fn start_leader_exit_observer(
    pgid: Pid,
    exit_status: Arc<ExitState>,
    _child: &mut Box<dyn Child + Send + Sync>,
) -> Result<ObserverOutcome, ObserverError> {
    use nix::sys::wait::{Id, WaitPidFlag, waitid};

    let reap_handoff = Arc::new(Mutex::new(ReapHandoff::default()));
    let observer_handoff = Arc::clone(&reap_handoff);
    thread::Builder::new()
        .name("pty-leader-observer".to_owned())
        .spawn(move || {
            loop {
                match waitid(Id::Pid(pgid), WaitPidFlag::WEXITED | WaitPidFlag::WNOWAIT) {
                    Ok(status) => {
                        record_leader_exit(&exit_status, leader_exit_from_wait_status(status));
                        break;
                    }
                    Err(Errno::EINTR) => {}
                    Err(Errno::ECHILD) => break,
                    Err(error) => {
                        crate::logging::log(format!("pty leader waitid error={error}"));
                        break;
                    }
                }
            }
            finish_observer_and_reap_handoff(&observer_handoff, &exit_status);
        })
        .context("spawn PTY leader observer thread")?;
    Ok(ObserverOutcome::Pinned {
        pgid,
        reap_handoff: Some(reap_handoff),
    })
}

/// Best-effort `SIGHUP` used from `Drop` while the leader is still unreaped
/// (pinning `pgid`). Never falls back to `kill(pgid, ...)` on `ESRCH`.
pub(super) fn best_effort_sighup(
    pinned_pgid: Option<Pid>,
    killer: Option<&mut Box<dyn ChildKiller + Send + Sync>>,
) {
    if let Some(pgid) = pinned_pgid {
        let _ = killpg(pgid, Signal::SIGHUP);
        return;
    }
    if let Some(killer) = killer {
        let _ = killer.kill();
    }
}

/// Bounded leader reap for `Drop` after signaling and clearing `pinned_pgid`.
///
/// Polls `try_wait()` for up to `DROP_REAP_GRACE` (50 ms) for fast-exiting or
/// already-zombie children. If the grace expires with `Ok(None)`, hands `child`
/// ownership to the running observer thread's handoff slot (or a fallback
/// detached reaper thread if the observer already exited) so `Drop` stays
/// strictly bounded and the child is still eventually reaped.
pub(super) fn reap_after_drop(
    mut child: Box<dyn Child + Send + Sync>,
    exit_status: Option<Arc<ExitState>>,
    reap_handoff: Option<ReapHandoffSlot>,
) {
    if let Ok(Some(status)) = child.try_wait() {
        if let Some(state) = exit_status.as_deref() {
            ensure_leader_exit_recorded(state, LeaderExit::from(status));
        }
        return;
    }
    let deadline = Instant::now() + DROP_REAP_GRACE;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if let Some(state) = exit_status.as_deref() {
                    ensure_leader_exit_recorded(state, LeaderExit::from(status));
                }
                return;
            }
            Ok(None) => {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                thread::sleep(DROP_REAP_SLICE.min(deadline.saturating_duration_since(now)));
            }
            Err(_) => return,
        }
    }

    if let Some(handoff) = reap_handoff {
        let mut state = handoff
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.observer_exited {
            state.pending_child = Some(child);
            drop(state);
            return;
        }
        drop(state);
    }

    match child.try_wait() {
        Ok(Some(status)) => {
            if let Some(state) = exit_status.as_deref() {
                ensure_leader_exit_recorded(state, LeaderExit::from(status));
            }
        }
        Ok(None) => spawn_fallback_reaper(child, exit_status),
        Err(_) => {}
    }
}

/// Terminate the PTY child and its process group with bounded escalation
/// (`SIGHUP` -> `SIGTERM` -> `SIGKILL`) within the 2-second total budget.
pub(super) fn terminate_and_wait_with_stages(
    exit_status: Option<&ExitState>,
    pinned_pgid: Option<Pid>,
    killer: Option<&mut Box<dyn ChildKiller + Send + Sync>>,
    stages: &[(Signal, Duration)],
) -> Result<(), AgentError> {
    let Some(exit_status) = exit_status else {
        return Ok(());
    };
    let Some(pgid) = pinned_pgid else {
        return terminate_via_fallback_killer(exit_status, killer);
    };

    if exit_recorded(exit_status)? && !process_group_has_live_members(pgid) {
        return Ok(());
    }

    for &(signal, budget) in stages {
        if exit_recorded(exit_status)? && !process_group_has_live_members(pgid) {
            return Ok(());
        }
        signal_pinned_group(pgid, signal)?;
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
    if exit_recorded(exit_status)? {
        return Ok(());
    }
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

fn signal_pinned_group(pgid: Pid, signal: Signal) -> Result<(), AgentError> {
    match killpg(pgid, signal) {
        Ok(()) | Err(Errno::ESRCH) => Ok(()),
        // On macOS/BSD, XNU `killpg` skips zombie members and returns `EPERM`
        // when only the unreaped zombie leader remains in `pgid`. Letting
        // `wait_for_group_drain` verify both leader exit and zero live members
        // still fails closed if anything remains running.
        #[cfg(any(
            target_os = "macos",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))]
        Err(Errno::EPERM) => Ok(()),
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

/// Whether `pgid` still contains at least one live (non-zombie) process while
/// the session leader remains pinned unreaped.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub(super) fn process_group_has_live_members(pgid: Pid) -> bool {
    // On macOS/BSD, `killpg(pgid, None)` returns `Ok(())` iff at least one live
    // non-zombie process belongs to `pgid`, and `Err(EPERM)` when only the
    // unreaped zombie leader remains.
    killpg(pgid, None).is_ok()
}

/// Whether `pgid` still contains at least one live non-leader member on Linux
/// (where `killpg(pgid, 0)` returns `Ok(())` even for an unreaped zombie leader).
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) fn process_group_has_live_members(pgid: Pid) -> bool {
    let leader_raw = pgid.as_raw();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return matches!(killpg(pgid, None), Ok(()) | Err(Errno::EPERM));
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(entry_pid) = name.parse::<i32>() else {
            continue;
        };
        if entry_pid == leader_raw {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        if proc_stat_matches_live_pgid(&stat, leader_raw) {
            return true;
        }
    }
    false
}

/// Pure parser for Linux `/proc/<pid>/stat` checking whether a process is live
/// (not zombie/dead) and belongs to `target_pgid`.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
pub(super) fn proc_stat_matches_live_pgid(stat: &str, target_pgid: i32) -> bool {
    let Some(after_comm) = stat.rsplit_once(')').map(|(_, rest)| rest) else {
        return false;
    };
    let mut fields = after_comm.split_ascii_whitespace();
    let Some(state) = fields.next() else {
        return false;
    };
    let _ppid = fields.next();
    let Some(pgrp) = fields.next().and_then(|val| val.parse::<i32>().ok()) else {
        return false;
    };
    pgrp == target_pgid && !matches!(state, "Z" | "X" | "x")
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
    while process_group_has_live_members(pgid) {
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
