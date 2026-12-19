//! Generation-scoped table of in-flight manual and skill launch preparations
//! owned by `BrainPanelState`.

pub(crate) mod retired;

use std::collections::BTreeMap;
use std::time::Instant;

use crate::agent::{
    AgentController, AgentError, CancelToken, LaunchRequest, PendingLaunch, PreparedLaunch,
    ReadinessState, ReadinessTracker,
};
use crate::skill_session::{SkillSessionKey, SkillSessionSpec};
use crate::tui::app_manual_session::ManualLaunchTarget;
pub(crate) use retired::{
    DeferredManualCleanup, ManualCleanupKind, RetainedFailedController, RetiredWorkers,
};

/// Logical target for an in-flight background preparation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PendingLaunchTarget {
    Main,
    Additional(String),
    Skill(SkillSessionKey),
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

/// Holds at most one active `PendingLaunch` per target, fencing drained
/// outcomes by exact generation and retaining canceled workers and failed-
/// shutdown controllers without blocking the UI thread.
#[derive(Default)]
pub(crate) struct PendingLaunchTable {
    admissions: super::admission::AdmissionRegistry,
    entries: BTreeMap<PendingLaunchTarget, PendingLaunch<PendingLaunchOutcome>>,
    authorized: BTreeMap<PendingLaunchTarget, u64>,
    readiness: BTreeMap<PendingLaunchTarget, (u64, ReadinessTracker)>,
    retired_workers: RetiredWorkers,
    retained_failed: Vec<RetainedFailedController>,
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

    #[cfg(test)]
    pub(crate) const fn set_next_generation_for_test(&mut self, next: u64) {
        self.admissions.set_next_generation_for_test(next);
    }

    #[must_use]
    pub(crate) const fn next_generation(&self) -> u64 {
        self.admissions.next_generation()
    }

    pub(crate) fn schedule(
        &mut self,
        target: PendingLaunchTarget,
        task: impl FnOnce(CancelToken) -> Result<PendingLaunchOutcome, AgentError> + Send + 'static,
    ) -> Result<u64, AgentError> {
        self.retired_workers.drain_finished();
        if self.has_retained_failed(&target) {
            return Err(AgentError::Frontend(
                "previous child cleanup is still pending; shut down the active child before spawning again"
                    .to_owned(),
            ));
        }
        if self.retired_workers.is_full() {
            return Err(AgentError::Frontend(
                "too many pending launch cleanups in flight; wait for them to finish".to_owned(),
            ));
        }
        // Coalesce duplicate in-flight Main launch intent rather than silently
        // superseding an already running preparation.
        if target == PendingLaunchTarget::Main
            && let Some(existing) = self.entries.get(&PendingLaunchTarget::Main)
        {
            return Ok(existing.generation());
        }
        // Refuse duplicate in-flight launches for the same Additional or Skill
        // target instead of silently superseding them.
        if self.entries.contains_key(&target) {
            return Err(AgentError::Frontend(
                "a launch for this session is already in progress".to_owned(),
            ));
        }
        let generation = self.admissions.allocate_generation().map_err(|_| {
            AgentError::Frontend("launch generation exhausted".to_owned())
        })?;
        self.readiness.remove(&target);
        self.authorized.insert(target.clone(), generation);
        let pending = PendingLaunch::spawn(generation, CancelToken::new(), task);
        self.entries.insert(target, pending);
        Ok(generation)
    }

    #[must_use]
    pub(crate) fn is_authorized(&self, target: &PendingLaunchTarget, generation: u64) -> bool {
        self.authorized.get(target).copied() == Some(generation)
    }

    pub(crate) fn cancel_target(&mut self, target: &PendingLaunchTarget) {
        self.authorized.remove(target);
        if let Some(mut pending) = self.entries.remove(target) {
            pending.cancel();
            if let Some(worker) = pending.take_worker() {
                self.retired_workers.push(worker);
            }
        }
        self.readiness.remove(target);
        self.retired_workers.drain_finished();
    }

    pub(crate) fn cancel_all(&mut self) {
        self.authorized.clear();
        for (_, mut pending) in std::mem::take(&mut self.entries) {
            pending.cancel();
            if let Some(worker) = pending.take_worker() {
                self.retired_workers.push(worker);
            }
        }
        self.readiness.clear();
        self.retired_workers.drain_finished();
    }

    pub(crate) fn drain_retired_workers(&mut self) {
        self.retired_workers.drain_finished();
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn retired_worker_count(&self) -> usize {
        self.retired_workers.len()
    }

    pub(crate) fn retain_failed(&mut self, retained: RetainedFailedController) {
        self.retained_failed.push(retained);
    }

    #[must_use]
    pub(crate) fn has_retained_failed(&self, target: &PendingLaunchTarget) -> bool {
        self.retained_failed
            .iter()
            .any(|item| item.target == *target)
    }

    pub(crate) fn take_retained_failed(&mut self) -> Vec<RetainedFailedController> {
        std::mem::take(&mut self.retained_failed)
    }

    #[must_use]
    pub(crate) fn has_pending(&self) -> bool {
        !self.entries.is_empty()
    }

    #[must_use]
    pub(crate) fn has_retained_cleanups(&self) -> bool {
        !self.retained_failed.is_empty()
    }

    pub(crate) fn track_readiness(
        &mut self,
        target: PendingLaunchTarget,
        tracker: ReadinessTracker,
    ) {
        let generation = self
            .authorized
            .get(&target)
            .copied()
            .unwrap_or_else(|| self.admissions.next_generation());
        self.readiness.insert(target, (generation, tracker));
    }

    pub(crate) fn poll_readiness(
        &mut self,
        now: Instant,
        mut is_alive: impl FnMut(&PendingLaunchTarget) -> bool,
    ) -> Vec<(PendingLaunchTarget, ReadinessState)> {
        let keys: Vec<PendingLaunchTarget> = self.readiness.keys().cloned().collect();
        let mut settled = Vec::new();
        for key in keys {
            let expected_gen = self.readiness.get(&key).map(|(g, _)| *g);
            let still_authorized = match (expected_gen, self.authorized.get(&key).copied()) {
                (Some(g), Some(auth)) => g == auth,
                (Some(_), None) => true,
                _ => false,
            };
            if !still_authorized {
                self.readiness.remove(&key);
                continue;
            }
            let alive = is_alive(&key);
            if let Some((_, tracker)) = self.readiness.get_mut(&key) {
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
        self.retired_workers.drain_finished();
        let mut ready = Vec::new();
        let keys: Vec<PendingLaunchTarget> = self.entries.keys().cloned().collect();
        for key in keys {
            let outcome = self
                .entries
                .get_mut(&key)
                .and_then(PendingLaunch::try_poll);
            if let Some(outcome) = outcome
                && let Some(mut entry) = self.entries.remove(&key)
            {
                if let Some(worker) = entry.take_worker() {
                    self.retired_workers.push(worker);
                }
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
        let gen1 = table
            .schedule(PendingLaunchTarget::Main, move |_cancel| {
                let _ = rx.recv_timeout(Duration::from_secs(2));
                Ok(PendingLaunchOutcome::Unit)
            })
            .expect("schedule gen1");
        assert_eq!(gen1, 1);
        assert!(table.has_pending());
        assert!(table.poll_ready().is_empty());

        let gen2 = table
            .schedule(PendingLaunchTarget::Additional("a1".to_owned()), |_| {
                Ok(PendingLaunchOutcome::Unit)
            })
            .expect("schedule gen2");
        assert_eq!(gen2, 2);
        let _gen3 = table
            .schedule(PendingLaunchTarget::Skill(SkillSessionKey::DailyTriage), |_| {
                Ok(PendingLaunchOutcome::Unit)
            })
            .expect("schedule gen3");
        table.cancel_target(&PendingLaunchTarget::Skill(SkillSessionKey::DailyTriage));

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
