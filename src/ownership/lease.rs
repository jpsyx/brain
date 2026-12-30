//! One launch's row, held by the controller that starts the agent.

use super::decision::Observed;
use super::guard::AgentGuard;
use super::handle::Ownership;
use super::model::{LaunchRow, LaunchState, SessionRole};
use super::schema::{Record, RecordError};
use crate::startup_migration::live::live_dir;

/// Dropping it before the agent starts queues its exact claim for cleanup. Afterwards only
/// proof does: a confirmed exit here, or recovery once this TUI is gone.
pub struct LaunchLease {
    ownership: Ownership,
    nonce: String,
    reserve_on_exit: bool,
    may_have_started: bool,
    spawning: Option<LaunchRow>,
    claimed: LaunchRow,
}

impl LaunchLease {
    pub(crate) fn nonce(&self) -> &str {
        &self.nonce
    }

    pub(super) fn new(ownership: Ownership, claimed: LaunchRow) -> Self {
        Self {
            ownership,
            nonce: claimed.launch_nonce.clone(),
            reserve_on_exit: matches!(claimed.role, SessionRole::Main),
            may_have_started: false,
            spawning: None,
            claimed,
        }
    }

    /// Commit this before the process can exist. Returns how to start it.
    pub fn mark_spawning(&mut self) -> Result<Option<AgentGuard>, RecordError> {
        let home = self.ownership.home();
        let guards = home.guards();
        let tui = self.ownership.tui_id();
        self.ownership.with_record(|record| {
            guards.create(&self.nonce)?;
            record.publish_spawning(tui, &self.nonce, &mut self.spawning)
        })?;
        let guard = home.guard_program.clone().map(|program| AgentGuard {
            program,
            lock: guards.lock(&self.nonce),
            live: live_dir(&home.path).join(&self.ownership.0.tui.live_lock),
        });
        self.may_have_started = true;
        Ok(guard)
    }

    /// Revalidate the captured launch after grant publication and its waits.
    pub(crate) fn recheck_before_spawn(&self) -> Result<(), RecordError> {
        self.write(|record| {
            self.spawning.as_ref().map_or(Ok(false), |published| {
                record.recheck_spawning(published, &self.claimed)
            })
        })
    }

    /// The controller refused at its final barrier without calling spawn.
    pub(crate) const fn cancel_before_spawn(&mut self) {
        self.may_have_started = false;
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

    pub(crate) fn try_mark_stopping(&self) -> Result<(), RecordError> {
        require_recorded(self.ownership.try_with_record(|record| {
            record.advance(self.ownership.tui_id(), &self.nonce, LaunchState::Stopping)
        })?)
    }

    pub(crate) fn try_confirm_exit(&mut self) -> Result<(), RecordError> {
        let tui = self.ownership.tui_id();
        self.ownership.try_with_record(|record| {
            if self.reserve_on_exit {
                record.advance(tui, &self.nonce, LaunchState::Reserved)
            } else {
                record.release(tui, &self.nonce)
            }
        })?;
        self.ownership.home().guards().remove(&self.nonce);
        self.may_have_started = true;
        Ok(())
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
        require_recorded(self.ownership.with_record(run)?)
    }
}

fn require_recorded(recorded: bool) -> Result<(), RecordError> {
    if recorded {
        Ok(())
    } else {
        Err(RecordError::Unavailable(
            "this launch is no longer recorded".to_owned(),
        ))
    }
}

impl Drop for LaunchLease {
    fn drop(&mut self) {
        if !self.may_have_started {
            self.ownership
                .abandon(self.spawning.as_ref().unwrap_or(&self.claimed).clone());
        }
    }
}
