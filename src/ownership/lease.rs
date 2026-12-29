//! One launch's row, held by the controller that starts the agent.

use super::decision::Observed;
use super::guard::AgentGuard;
use super::handle::Ownership;
use super::model::{LaunchState, SessionRole};
use super::schema::{Record, RecordError};
use crate::startup_migration::live::live_dir;

/// Dropping it before the agent starts gives the claim back. Afterwards only
/// proof does: a confirmed exit here, or recovery once this TUI is gone.
pub struct LaunchLease {
    ownership: Ownership,
    nonce: String,
    reserve_on_exit: bool,
    may_have_started: bool,
}

impl LaunchLease {
    pub(super) const fn new(ownership: Ownership, nonce: String, role: SessionRole) -> Self {
        Self {
            ownership,
            nonce,
            reserve_on_exit: matches!(role, SessionRole::Main),
            may_have_started: false,
        }
    }

    /// Commit this before the process can exist. Returns how to start it.
    pub fn mark_spawning(&mut self) -> Result<Option<AgentGuard>, RecordError> {
        let home = self.ownership.home();
        let guards = home.guards();
        let tui = self.ownership.tui_id();
        self.write(|record| {
            guards.create(&self.nonce)?;
            record.advance(tui, &self.nonce, LaunchState::Spawning)
        })?;
        let guard = home.guard_program.clone().map(|program| AgentGuard {
            program,
            lock: guards.lock(&self.nonce),
            live: live_dir(&home.path).join(&self.ownership.0.tui.live_lock),
        });
        self.may_have_started = true;
        Ok(guard)
    }

    /// Remember launch failure without releasing a possibly live group.
    pub(crate) const fn mark_failed(&mut self) {
        self.reserve_on_exit = false;
    }

    /// The launch failed and no process group remains.
    pub fn spawn_failed(&mut self) -> Result<(), RecordError> {
        self.mark_failed();
        self.release()
    }

    /// Record the process right after it started, then its start time from a
    /// worker, because reading that is slow.
    pub fn mark_running(&self, pid: u32) -> Result<(), RecordError> {
        let ownership = self.ownership.clone();
        let nonce = self.nonce.clone();
        self.write(|record| record.record_agent(self.ownership.tui_id(), &self.nonce, pid))?;
        std::thread::spawn(move || {
            if let Observed::Started(started) = ownership.0.home.probe.started(pid) {
                let tui = ownership.tui_id();
                let _ = ownership
                    .with_record(|record| record.record_start_time(tui, &nonce, pid, &started));
            }
        });
        Ok(())
    }

    pub fn mark_stopping(&self) -> Result<(), RecordError> {
        self.write(|record| {
            record.advance(self.ownership.tui_id(), &self.nonce, LaunchState::Stopping)
        })
    }

    /// The controller confirmed that the whole process group exited. A closed
    /// successfully launched Main keeps its conversation for this TUI.
    pub fn confirm_exit(&mut self) -> Result<(), RecordError> {
        if self.reserve_on_exit {
            let tui = self.ownership.tui_id();
            // Without a row there is nothing to keep.
            self.ownership
                .with_record(|record| record.advance(tui, &self.nonce, LaunchState::Reserved))?;
            self.ownership.home().guards().remove(&self.nonce);
            self.may_have_started = true;
            return Ok(());
        }
        self.release()
    }

    /// Give the claim back. Only for a launch without a live process group.
    pub fn release(&mut self) -> Result<(), RecordError> {
        let tui = self.ownership.tui_id();
        self.ownership
            .with_record(|record| record.release(tui, &self.nonce))?;
        self.ownership.home().guards().remove(&self.nonce);
        self.may_have_started = true;
        Ok(())
    }

    fn write(
        &self,
        run: impl FnOnce(&mut Record) -> Result<bool, RecordError>,
    ) -> Result<(), RecordError> {
        if self.ownership.with_record(run)? {
            return Ok(());
        }
        Err(RecordError::Unavailable(
            "this launch is no longer recorded".to_owned(),
        ))
    }
}

impl Drop for LaunchLease {
    fn drop(&mut self) {
        if !self.may_have_started {
            let _ = self.release();
        }
    }
}
