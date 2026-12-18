//! Generation-scoped table of in-flight manual and skill launch preparations
//! owned by `BrainPanelState`.

use std::collections::BTreeMap;
use std::time::Instant;

use crate::agent::{
    AgentController, AgentError, CancelToken, LaunchRequest, PendingLaunch, PreparedLaunch,
    ReadinessState, ReadinessTracker,
};
use crate::skill_session::SkillSessionSpec;
use crate::tui::app_manual_session::ManualLaunchTarget;

/// Logical target for an in-flight background preparation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PendingLaunchTarget {
    Main,
    Additional(String),
    Skill(String),
}

/// Prepared manual-session payload handed back from the worker thread to the
/// owning TUI thread for final SQLite claim/registration and fast spawn.
pub(crate) struct SettledManualLaunch {
    pub(crate) target: ManualLaunchTarget,
    pub(crate) request: LaunchRequest,
    pub(crate) controller: AgentController,
    pub(crate) prepared: PreparedLaunch,
    pub(crate) response_id: String,
    pub(crate) resumed_session_id: Option<String>,
    pub(crate) skipped_missing: bool,
    pub(crate) select_on_ready: bool,
}

/// Prepared skill-session payload handed back from the worker thread to the
/// owning TUI thread for fast spawn and tab attachment.
pub(crate) struct SettledSkillLaunch {
    pub(crate) spec: SkillSessionSpec,
    pub(crate) token: String,
    pub(crate) controller: AgentController,
    pub(crate) prepared: PreparedLaunch,
}

/// Settled result from one background `Preparation::begin` worker.
pub(crate) enum PendingLaunchOutcome {
    Manual(Box<SettledManualLaunch>),
    Skill(Box<SettledSkillLaunch>),
    SkillFailed {
        spec: SkillSessionSpec,
        token: String,
        error: AgentError,
    },
    #[cfg(test)]
    Unit,
}

/// Completed preparation popped from the nonblocking poll loop.
pub(crate) struct SettledPendingLaunch {
    pub(crate) target: PendingLaunchTarget,
    pub(crate) generation: u64,
    pub(crate) outcome: Result<PendingLaunchOutcome, AgentError>,
}

/// Holds at most one active `PendingLaunch` per target, cancelling superseded
/// or closed targets immediately without blocking the UI thread.
#[derive(Default)]
pub(crate) struct PendingLaunchTable {
    next_generation: u64,
    entries: BTreeMap<PendingLaunchTarget, PendingLaunch<PendingLaunchOutcome>>,
    readiness: BTreeMap<PendingLaunchTarget, ReadinessTracker>,
    #[cfg(test)]
    async_workers_for_test: bool,
}

impl PendingLaunchTable {
    #[cfg(test)]
    pub(crate) const fn deterministic_drain(&self) -> bool {
        !self.async_workers_for_test
    }

    #[cfg(test)]
    pub(crate) const fn set_async_workers_for_test(&mut self) {
        self.async_workers_for_test = true;
    }
    pub(crate) fn schedule(
        &mut self,
        target: PendingLaunchTarget,
        task: impl FnOnce(CancelToken) -> Result<PendingLaunchOutcome, AgentError> + Send + 'static,
    ) -> u64 {
        self.next_generation = self.next_generation.saturating_add(1);
        let generation = self.next_generation;
        if let Some(previous) = self.entries.remove(&target) {
            previous.cancel();
        }
        self.readiness.remove(&target);
        let pending = PendingLaunch::spawn(generation, CancelToken::new(), task);
        self.entries.insert(target, pending);
        generation
    }

    pub(crate) fn cancel_target(&mut self, target: &PendingLaunchTarget) {
        if let Some(pending) = self.entries.remove(target) {
            pending.cancel();
        }
        self.readiness.remove(target);
    }

    pub(crate) fn cancel_all(&mut self) {
        for (_, pending) in std::mem::take(&mut self.entries) {
            pending.cancel();
        }
        self.readiness.clear();
    }

    #[must_use]
    pub(crate) fn has_pending(&self) -> bool {
        !self.entries.is_empty()
    }

    pub(crate) fn track_readiness(
        &mut self,
        target: PendingLaunchTarget,
        tracker: ReadinessTracker,
    ) {
        self.readiness.insert(target, tracker);
    }

    pub(crate) fn poll_readiness(
        &mut self,
        now: Instant,
        mut is_alive: impl FnMut(&PendingLaunchTarget) -> bool,
    ) -> Vec<(PendingLaunchTarget, ReadinessState)> {
        let keys: Vec<PendingLaunchTarget> = self.readiness.keys().cloned().collect();
        let mut settled = Vec::new();
        for key in keys {
            let alive = is_alive(&key);
            if let Some(tracker) = self.readiness.get_mut(&key) {
                let state = tracker.poll(now, alive);
                if state != ReadinessState::Pending {
                    self.readiness.remove(&key);
                    settled.push((key, state));
                }
            }
        }
        settled
    }

    pub(crate) fn poll_ready(&mut self) -> Vec<SettledPendingLaunch> {
        let mut ready = Vec::new();
        let keys: Vec<PendingLaunchTarget> = self.entries.keys().cloned().collect();
        for key in keys {
            let outcome = self
                .entries
                .get_mut(&key)
                .and_then(PendingLaunch::try_poll);
            if let Some(outcome) = outcome
                && let Some(entry) = self.entries.remove(&key)
            {
                ready.push(SettledPendingLaunch {
                    target: key,
                    generation: entry.generation(),
                    outcome,
                });
            }
        }
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn table_polls_without_blocking_and_cancels_superseded_or_closed_targets() {
        let mut table = PendingLaunchTable::default();
        let (tx, rx) = mpsc::channel::<()>();
        let gen1 = table.schedule(PendingLaunchTarget::Main, move |_cancel| {
            let _ = rx.recv_timeout(Duration::from_secs(2));
            Ok(PendingLaunchOutcome::Unit)
        });
        assert_eq!(gen1, 1);
        assert!(table.has_pending());
        assert!(table.poll_ready().is_empty());

        let gen2 = table.schedule(PendingLaunchTarget::Additional("a1".to_owned()), |_| {
            Ok(PendingLaunchOutcome::Unit)
        });
        assert_eq!(gen2, 2);
        let _gen3 = table.schedule(PendingLaunchTarget::Skill("triage".to_owned()), |_| {
            Ok(PendingLaunchOutcome::Unit)
        });
        table.cancel_target(&PendingLaunchTarget::Skill("triage".to_owned()));

        let _ = tx.send(());
        let mut settled = Vec::new();
        for _ in 0..100 {
            settled.extend(table.poll_ready());
            if !table.has_pending() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!table.has_pending());
        assert_eq!(settled.len(), 2);
        assert!(
            settled
                .iter()
                .all(|s| !matches!(s.target, PendingLaunchTarget::Skill(_)))
        );
    }
}
