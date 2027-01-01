//! PTY-backed brain panel: spawns a shell command under a pseudoterminal,
//! parses its byte stream through `vt100`, and exposes the resulting screen
//! buffer for `tui-term` to render.
//!
//! Lifetime:
//!   - `spawn()` creates the PTY, attaches a non-reaping leader-exit observer
//!     that records the exit status into `exit_status` while keeping the leader
//!     pinned until drain/reap, and kicks off two I/O threads (reader → parser,
//!     writer ← channel).
//!   - `send()` pushes bytes from the host's key handler into the writer
//!     channel (and thus the child's stdin).
//!   - `resize()` resizes both the kernel-side winsize and the parser grid
//!     so the child re-flows to the pane's current dimensions.
//!   - `is_alive()` polls `exit_status`; the brain shell uses this to decide
//!     whether to keep forwarding keys or show the "exited" footer.
//!
//! The transport is frontend-neutral: adapters supply a complete launch spec,
//! and this module owns only the pseudoterminal process and byte stream.

use std::{
    io::{Read, Write},
    path::Path,
    sync::{Arc, Condvar, Mutex, RwLock, mpsc},
    thread,
    time::Duration,
};

use anyhow::{Context, Result};
use portable_pty::{
    Child, ChildKiller, CommandBuilder, MasterPty, NativePtySystem, PtySize, PtySystem,
};

use crate::agent::{
    AgentError, AgentTransport, ChildExitObservation, InputSequence, InputWrite, LaunchSpec,
};
use crate::ownership::guard::AgentGuard;

mod narrow;
mod observer;
mod replacement;
mod shutdown;

pub(crate) use replacement::PLACEHOLDER;
use replacement::ReplacementFilter;
use shutdown::{ExitState, ObserverOutcome, ReapHandoffSlot};

/// Rows of scrollback the vt100 parser retains for the brain panel, so the
/// user can mouse-wheel back through the agent's output. The panel has no
/// native terminal scrollback (it's painted inside our alternate screen),
/// so this is the only history available; ~10k rows is plenty for a long
/// brain run and costs little memory at the panel's width.
const SCROLLBACK_LEN: usize = 10_000;
const QUERY_TAIL_MAX_BYTES: usize = 16;

/// Match safe VT/ANSI terminal capability queries from a PTY byte stream and
/// return the protocol-only replies (`vt100::Parser` is a passive screen
/// buffer and does not synthesize responses). Never emits Enter/newlines.
fn terminal_query_responses(
    pending: &mut Vec<u8>,
    chunk: &[u8],
    cursor_row: u16,
    cursor_col: u16,
) -> Vec<u8> {
    pending.extend_from_slice(chunk);
    let mut responses = Vec::new();
    let mut index = 0;
    let mut last_consumed = 0;
    while index < pending.len() {
        if pending[index] != 0x1b {
            index += 1;
            continue;
        }
        let rest = &pending[index..];
        let matched = if rest.starts_with(b"\x1b[6n") {
            let reply = format!("\x1b[{cursor_row};{cursor_col}R");
            responses.extend_from_slice(reply.as_bytes());
            Some(4)
        } else if rest.starts_with(b"\x1b[0c") {
            responses.extend_from_slice(b"\x1b[?62;c");
            Some(4)
        } else if rest.starts_with(b"\x1b[c") {
            responses.extend_from_slice(b"\x1b[?62;c");
            Some(3)
        } else if rest.starts_with(b"\x1b]10;?\x07") {
            responses.extend_from_slice(b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\");
            Some(7)
        } else if rest.starts_with(b"\x1b]10;?\x1b\\") {
            responses.extend_from_slice(b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\");
            Some(8)
        } else if rest.starts_with(b"\x1b]11;?\x07") {
            responses.extend_from_slice(b"\x1b]11;rgb:0000/0000/0000\x1b\\");
            Some(7)
        } else if rest.starts_with(b"\x1b]11;?\x1b\\") {
            responses.extend_from_slice(b"\x1b]11;rgb:0000/0000/0000\x1b\\");
            Some(8)
        } else {
            None
        };
        if let Some(len) = matched {
            index += len;
            last_consumed = index;
        } else {
            index += 1;
        }
    }
    if last_consumed > 0 {
        pending.drain(..last_consumed);
    }
    if pending.len() > QUERY_TAIL_MAX_BYTES {
        let drop_len = pending.len() - QUERY_TAIL_MAX_BYTES;
        pending.drain(..drop_len);
    }
    responses
}

pub struct PtyPane {
    /// Its screen holds the noncharacter U+FDD0 where the agent printed U+FFFD,
    /// so a reader must map it back, as [`PtyPane::contents`] does.
    pub parser: Arc<RwLock<vt100::Parser>>,
    writer_tx: Option<mpsc::Sender<InputWrite>>,
    master: Option<Box<dyn MasterPty + Send>>,
    child: Option<Box<dyn Child + Send + Sync>>,
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
    pinned_pgid: Option<nix::unistd::Pid>,
    child_pid: Option<u32>,
    exit_status: Option<Arc<ExitState>>,
    reap_handoff: Option<ReapHandoffSlot>,
    group_drained: bool,
    observer_pending: bool,
    pub rows: u16,
    pub cols: u16,
}

impl PtyPane {
    /// Construct a dormant PTY transport with its initial terminal size.
    #[must_use]
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            parser: Arc::new(RwLock::new(vt100::Parser::new(rows, cols, SCROLLBACK_LEN))),
            writer_tx: None,
            master: None,
            child: None,
            killer: None,
            pinned_pgid: None,
            child_pid: None,
            exit_status: None,
            reap_handoff: None,
            group_drained: true,
            observer_pending: false,
            rows,
            cols,
        }
    }

    /// Spawn `/bin/sh -c <command>` so shell command syntax works without
    /// loading an interactive or login profile. Extra `env` vars are injected
    /// into the child; brain uses them to propagate the selected
    /// workspace/actor identity plus
    /// `BRAIN_INSTANCE_ID` / `BRAIN_PID` / `BRAIN_STATE_DB` into the agent so the
    /// SessionStart hook can attribute the session to the selected state DB.
    pub fn spawn_shell_command_with_env(
        command: &str,
        env: &[(String, String)],
        cwd: &Path,
        rows: u16,
        cols: u16,
    ) -> Result<Self> {
        let mut pane = Self::new(rows, cols);
        pane.start_shell_command(None, command, env, cwd)?;
        Ok(pane)
    }

    fn start_shell_command(
        &mut self,
        guard: Option<&AgentGuard>,
        command: &str,
        env: &[(String, String)],
        cwd: &Path,
    ) -> Result<()> {
        let mut cmd = shell_command(guard, command);
        cmd.env_clear();
        // Start the child in the selected workspace from the first instant,
        // before a compatibility command's own `cd` can run.
        cmd.cwd(cwd);
        // Agent frontends (and most TUIs spawned underneath) look at TERM to pick
        // capabilities; xterm-256color is a safe lowest common denominator
        // that vt100 emulates well.
        cmd.env("TERM", "xterm-256color");
        for (k, v) in env {
            cmd.env(k, v);
        }
        // Env values never reach the log; only how many keys were injected.
        let env_keys = env.len() + 1;
        match self.start(cmd) {
            Ok(()) => {
                crate::logging::log(format!(
                    "pty spawn rows={} cols={} env_keys={env_keys}",
                    self.rows, self.cols
                ));
                Ok(())
            }
            Err(error) => {
                crate::logging::log(format!(
                    "pty spawn failed rows={} cols={} env_keys={env_keys} error={error:#}",
                    self.rows, self.cols
                ));
                Err(error)
            }
        }
    }

    fn start(&mut self, cmd: CommandBuilder) -> Result<()> {
        self.start_with_observer(cmd, shutdown::start_leader_exit_observer)
    }

    fn start_with_observer(
        &mut self,
        cmd: CommandBuilder,
        observe: impl FnOnce(
            nix::unistd::Pid,
            Arc<ExitState>,
            &mut Box<dyn Child + Send + Sync>,
        ) -> std::result::Result<ObserverOutcome, shutdown::ObserverError>,
    ) -> Result<()> {
        let pty_system = NativePtySystem::default();
        let pair = pty_system
            .openpty(PtySize {
                rows: self.rows,
                cols: self.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| anyhow::anyhow!("openpty failed: {e}"))?;

        let mut reader = pair
            .master
            .try_clone_reader()
            .context("try_clone_reader failed")?;
        let mut writer = pair.master.take_writer().context("take_writer failed")?;
        let parser = Arc::new(RwLock::new(vt100::Parser::new(
            self.rows,
            self.cols,
            SCROLLBACK_LEN,
        )));
        let exit_status: Arc<ExitState> = Arc::new((Mutex::new(None), Condvar::new()));
        let (writer_tx, writer_rx) = mpsc::channel::<InputWrite>();

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| anyhow::anyhow!("spawn_command failed: {e}"))?;
        let spawned_pid = child.process_id();

        // Non-reaping leader observer: attach immediately after `spawn_command`
        // (before logging or spawning I/O threads) to minimize the fast-exit
        // attach window while keeping the leader unreaped as a zombie pinning
        // both PID and PGID in the kernel until `shutdown()` drains the group
        // (or `Drop` signals and reaps/hands off).
        let (retained_child, killer, pinned_pgid, live_child_pid, reap_handoff, group_drained) =
            if let Some(pgid) = spawned_pid.and_then(shutdown::safe_pgid) {
                match observe(pgid, Arc::clone(&exit_status), &mut child) {
                    Ok(ObserverOutcome::Pinned { pgid, reap_handoff }) => {
                        let killer = child.clone_killer();
                        (
                            Some(child),
                            Some(killer),
                            Some(pgid),
                            spawned_pid,
                            reap_handoff,
                            false,
                        )
                    }
                    Ok(ObserverOutcome::AlreadyDrainedAndReaped) => {
                        (None, None, None, None, None, true)
                    }
                    Err(shutdown::ObserverError::Unobserved(error)) => {
                        drop(pair.slave);
                        self.retain_unobserved(child, pgid, exit_status);
                        // No reader was started. Closing all master handles lets
                        // macOS finish child exit without waiting on undrained output.
                        return Err(error);
                    }
                    Err(shutdown::ObserverError::Drained(error)) => {
                        // The only reap attempt follows proof of an empty group.
                        // Its PID must never become a signal target after that.
                        drop(pair.slave);
                        return Err(error);
                    }
                }
            } else {
                let killer = child.clone_killer();
                let exit_status = Arc::clone(&exit_status);
                thread::spawn(move || match child.wait() {
                    Ok(status) => {
                        shutdown::record_leader_exit(&exit_status, status.into());
                    }
                    Err(error) => {
                        crate::logging::log(format!("pty child wait error={error}"));
                    }
                });
                (None, Some(killer), None, spawned_pid, None, false)
            };

        // Keep `slave` alive only long enough to spawn; dropping it lets the
        // reader see EOF on the master once the child closes its controlling tty.
        drop(pair.slave);

        crate::logging::log(format!(
            "pty child spawned pid={}",
            spawned_pid.map_or_else(|| "unknown".to_owned(), |pid| pid.to_string())
        ));

        // Reader: PTY master → vt100 parser (plus safe VT capability query replies).
        {
            let parser = Arc::clone(&parser);
            let query_tx = writer_tx.clone();
            thread::spawn(move || {
                let mut buf = [0u8; 8192];
                let mut query_tail = Vec::with_capacity(QUERY_TAIL_MAX_BYTES * 2);
                let mut total_bytes: u64 = 0;
                let mut replacements = ReplacementFilter::default();
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Err(error) => {
                            crate::logging::log(format!(
                                "pty reader error bytes_read={total_bytes} error={error}"
                            ));
                            break;
                        }
                        Ok(n) => {
                            total_bytes = total_bytes.saturating_add(u64::try_from(n).unwrap_or(0));
                            let shown = replacements.filter(&buf[..n]);
                            let (cursor_row, cursor_col) =
                                parser.write().map_or((1, 1), |mut p| {
                                    p.process(&shown);
                                    let (row, col) = p.screen().cursor_position();
                                    (row.saturating_add(1), col.saturating_add(1))
                                });
                            let reply = terminal_query_responses(
                                &mut query_tail,
                                &buf[..n],
                                cursor_row,
                                cursor_col,
                            );
                            if !reply.is_empty() {
                                let _ = query_tx.send(InputWrite {
                                    settle: Duration::ZERO,
                                    bytes: reply,
                                });
                            }
                        }
                    }
                }
                if let Ok(mut p) = parser.write() {
                    p.process(&replacements.finish());
                }
            });
        }

        // Writer: mpsc channel → PTY master. A write may ask to be held back
        // until the child has had time to act on the one before it, so the
        // wait happens here rather than on the UI thread that queued it.
        {
            thread::spawn(move || {
                while let Ok(write) = writer_rx.recv() {
                    if !write.settle.is_zero() {
                        thread::sleep(write.settle);
                    }
                    if let Err(error) = writer.write_all(&write.bytes) {
                        crate::logging::log(format!(
                            "pty writer error bytes={} error={error}",
                            write.bytes.len()
                        ));
                        break;
                    }
                    if let Err(error) = writer.flush() {
                        crate::logging::log(format!("pty writer flush error={error}"));
                        break;
                    }
                }
            });
        }

        self.parser = parser;
        self.writer_tx = Some(writer_tx);
        self.master = Some(pair.master);
        self.child = retained_child;
        self.killer = killer;
        self.pinned_pgid = pinned_pgid;
        self.child_pid = live_child_pid;
        self.exit_status = Some(exit_status);
        self.reap_handoff = reap_handoff;
        self.group_drained = group_drained;
        Ok(())
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        if rows == self.rows && cols == self.cols {
            return;
        }
        self.rows = rows;
        self.cols = cols;
        if let Some(master) = self.master.as_ref()
            && let Err(error) = master.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
        {
            crate::logging::log(format!(
                "pty resize failed rows={rows} cols={cols} error={error}"
            ));
        }
        if let Ok(mut p) = self.parser.write() {
            narrow::set_size(&mut p, rows, cols);
        }
    }

    pub fn send(&self, bytes: Vec<u8>) {
        if let Some(writer_tx) = self.writer_tx.as_ref() {
            let byte_count = bytes.len();
            if writer_tx
                .send(InputWrite {
                    settle: std::time::Duration::ZERO,
                    bytes,
                })
                .is_err()
            {
                crate::logging::log(format!(
                    "pty send failed bytes={byte_count} error=input channel closed"
                ));
            }
        }
    }

    /// Current scrollback offset: rows above the live tail currently in
    /// view. `0` means pinned to the bottom (live output). Test-only — the
    /// event loop scrolls blindly via `scroll_up` / `scroll_down`.
    #[cfg(test)]
    #[must_use]
    pub fn scrollback_offset(&self) -> usize {
        self.parser.read().map_or(0, |p| p.screen().scrollback())
    }

    /// Scroll the view `n` rows up into history. vt100 clamps the request
    /// to the actual amount of scrollback available, so over-scrolling
    /// stops cleanly at the top.
    pub fn scroll_up(&self, n: usize) {
        if let Ok(mut p) = self.parser.write() {
            let target = p.screen().scrollback().saturating_add(n);
            p.screen_mut().set_scrollback(target);
        }
    }

    /// Scroll the view `n` rows back down toward the live tail, saturating
    /// at `0` (the live output).
    pub fn scroll_down(&self, n: usize) {
        if let Ok(mut p) = self.parser.write() {
            let target = p.screen().scrollback().saturating_sub(n);
            p.screen_mut().set_scrollback(target);
        }
    }

    /// Snap back to the live tail. Called when a key is forwarded to the
    /// brain panel so typing always jumps the user to the prompt.
    pub fn scroll_to_bottom(&self) {
        if let Ok(mut p) = self.parser.write() {
            p.screen_mut().set_scrollback(0);
        }
    }

    /// Snapshot the visible terminal contents for a completed remote reply.
    #[must_use]
    pub fn contents(&self) -> String {
        self.parser.read().map_or_else(
            |_| String::new(),
            |parser| parser.screen().contents().replace(PLACEHOLDER, "\u{fffd}"),
        )
    }

    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.exit_status
            .as_ref()
            .is_some_and(|status| status.0.lock().is_ok_and(|slot| slot.is_none()))
    }

    /// Exact child exit observation backed by the waiter thread's mutex.
    #[must_use]
    pub fn exit_observation(&self) -> ChildExitObservation {
        let Some(status) = self.exit_status.as_ref() else {
            return ChildExitObservation::Unknown;
        };
        let Ok(guard) = status.0.lock() else {
            return ChildExitObservation::Unknown;
        };
        guard
            .as_ref()
            .map_or(ChildExitObservation::Running, |exit| {
                ChildExitObservation::Exited {
                    success: exit.success,
                }
            })
    }

    fn reap_and_mark_drained(&mut self) {
        self.reap_handoff = None;
        if let Some(mut child) = self.child.take() {
            match child.wait() {
                Ok(status) => {
                    if let Some(exit_state) = self.exit_status.as_deref() {
                        shutdown::ensure_leader_exit_recorded(exit_state, status.into());
                    }
                }
                Err(error) => {
                    crate::logging::log(format!("pty child reap error={error}"));
                }
            }
        }
        self.pinned_pgid = None;
        self.child_pid = None;
        self.killer = None;
        self.master = None;
        self.group_drained = true;
    }

    fn shutdown_with_stages(
        &mut self,
        stages: &[(nix::sys::signal::Signal, Duration)],
    ) -> Result<(), AgentError> {
        self.retry_observer()?;
        if self.group_drained || self.exit_status.is_none() {
            self.writer_tx = None;
            self.master = None;
            return Ok(());
        }
        crate::logging::log("pty shutdown draining process group");
        let started = std::time::Instant::now();
        self.writer_tx = None;
        match shutdown::terminate_and_wait_with_stages(
            self.exit_status.as_deref(),
            self.pinned_pgid,
            self.killer.as_mut(),
            stages,
        ) {
            Ok(()) => {
                self.reap_and_mark_drained();
                crate::logging::log(format!(
                    "pty shutdown ok elapsed_ms={}",
                    started.elapsed().as_millis()
                ));
                Ok(())
            }
            Err(error) => {
                crate::logging::log(format!(
                    "pty shutdown timed out elapsed_ms={} error={error}",
                    started.elapsed().as_millis()
                ));
                Err(error)
            }
        }
    }
}

impl AgentTransport for PtyPane {
    fn prepare_spawn(&mut self) -> Result<(), AgentError> {
        if self.is_alive() {
            return Err(AgentError::Transport(
                "cannot replace a running PTY child".to_owned(),
            ));
        }
        if !self.group_drained && self.child.is_some() {
            if self
                .pinned_pgid
                .is_some_and(shutdown::process_group_has_live_members)
            {
                return Err(AgentError::Transport(
                    "cannot replace a PTY child with live process-group descendants".to_owned(),
                ));
            }
            self.reap_and_mark_drained();
        }
        Ok(())
    }

    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        self.prepare_spawn()?;
        self.start_shell_command(
            spec.guard.as_ref(),
            &spec.command,
            &spec.environment,
            &spec.cwd,
        )
        .map_err(|error| AgentError::Transport(format!("{error:#}")))
    }

    fn send(&mut self, input: InputSequence) -> Result<(), AgentError> {
        if !self.is_alive() {
            crate::logging::log("pty transport send failed error=child not running");
            return Err(AgentError::Transport("PTY child is not running".to_owned()));
        }
        let writer_tx = self.writer_tx.as_ref().ok_or_else(|| {
            crate::logging::log("pty transport send failed error=child not running");
            AgentError::Transport("PTY child is not running".to_owned())
        })?;
        for write in input.into_writes() {
            writer_tx.send(write).map_err(|_| {
                crate::logging::log("pty transport send failed error=input channel closed");
                AgentError::Transport("PTY input channel is closed".to_owned())
            })?;
        }
        Ok(())
    }

    fn snapshot(&self) -> String {
        self.contents()
    }

    fn is_alive(&self) -> bool {
        Self::is_alive(self)
    }

    fn exit_observation(&self) -> ChildExitObservation {
        Self::exit_observation(self)
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.shutdown_with_stages(&shutdown::DEFAULT_SHUTDOWN_STAGES)
    }

    fn terminal_screen(&self) -> Option<Arc<RwLock<vt100::Parser>>> {
        Some(Arc::clone(&self.parser))
    }

    fn resize(&mut self, rows: u16, cols: u16) {
        Self::resize(self, rows, cols);
    }

    fn scroll_up(&mut self, rows: usize) {
        Self::scroll_up(self, rows);
    }

    fn scroll_down(&mut self, rows: usize) {
        Self::scroll_down(self, rows);
    }

    fn scroll_to_bottom(&mut self) {
        Self::scroll_to_bottom(self);
    }

    fn terminal_rows(&self) -> u16 {
        self.rows
    }

    fn child_pid(&self) -> Option<u32> {
        self.child_pid
    }
}

impl Drop for PtyPane {
    fn drop(&mut self) {
        // Never touch PID/PGID once the process group is already drained and reaped.
        if self.group_drained || self.exit_status.is_none() {
            return;
        }
        self.writer_tx = None;
        self.master = None;
        if let Some(pgid) = self.pinned_pgid {
            if self.is_alive() || shutdown::process_group_has_live_members(pgid) {
                shutdown::best_effort_sighup(Some(pgid), self.killer.as_mut());
            }
        } else if self.is_alive() {
            shutdown::best_effort_sighup(None, self.killer.as_mut());
        }
        // All `killpg` / killer signaling is finished; clear PID/PGID handles
        // before bounded synchronous reaping or asynchronous observer handoff.
        self.pinned_pgid = None;
        self.child_pid = None;
        self.killer = None;
        self.group_drained = true;
        if let Some(child) = self.child.take() {
            shutdown::reap_after_drop(child, self.exit_status.clone(), self.reap_handoff.take());
        }
    }
}

/// `command` in a shell, below its guard when the launch has one. The guard then
/// leads the process group that every stop here signals.
fn shell_command(guard: Option<&AgentGuard>, command: &str) -> CommandBuilder {
    let (program, arguments) = guard.map_or_else(
        || ("/bin/sh".into(), vec!["-c".into(), command.into()]),
        |guard| {
            (
                guard.program.clone().into_os_string(),
                guard.arguments(command),
            )
        },
    );
    let mut builder = CommandBuilder::new(program);
    builder.args(arguments);
    builder
}

#[cfg(test)]
mod shutdown_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod observer_failure_tests;
