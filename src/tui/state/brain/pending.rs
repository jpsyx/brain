//! Generation-scoped table of in-flight manual and skill launch preparations
//! owned by `BrainPanelState`.

use std::collections::BTreeMap;
use std::time::Instant;

use crate::agent::{
    AgentError, CancelToken, PendingLaunch, ReadinessState, ReadinessTracker,
};

/// Logical target for an in-flight background preparation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PendingLaunchTarget {
    Main,
    Additional(String),
    Skill(String),
}

/// Completed preparation popped from the nonblocking poll loop.
pub(crate) struct SettledPendingLaunch {
    pub(crate) target: PendingLaunchTarget,
    pub(crate) generation: u64,
    pub(crate) outcome: Result<(), AgentError>,
}

/// Holds at most one active `PendingLaunch` per target, cancelling superseded
/// or closed targets immediately without blocking the UI thread.
#[derive(Default)]
pub(crate) struct PendingLaunchTable {
    next_generation: u64,
    entries: BTreeMap<PendingLaunchTarget, PendingLaunch<()>>,
    readiness: BTreeMap<PendingLaunchTarget, ReadinessTracker>,
}

impl PendingLaunchTable {
    pub(crate) fn schedule(
        &mut self,
        target: PendingLaunchTarget,
        task: impl FnOnce(CancelToken) -> Result<(), AgentError> + Send + 'static,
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
                && let Some(pending) = self.entries.remove(&key)
            {
                ready.push(SettledPendingLaunch {
                    target: key,
                    generation: pending.generation(),
                    outcome,
                });
            }
        }
        ready
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn table_schedules_supersedes_cancels_and_polls_without_blocking() {
        let mut table = PendingLaunchTable::default();
        assert!(!table.has_pending());

        let gate = Arc::new(Barrier::new(2));
        let worker_gate = Arc::clone(&gate);
        let gen1 = table.schedule(PendingLaunchTarget::Main, move |_cancel| {
            worker_gate.wait();
            Ok(())
        });
        assert!(table.has_pending());
        assert!(table.poll_ready().is_empty());

        let gen2 = table.schedule(PendingLaunchTarget::Additional("a1".to_owned()), |_| Ok(()));
        assert!(gen2 > gen1);
        let _gen3 = table.schedule(PendingLaunchTarget::Skill("triage".to_owned()), |_| Ok(()));
        table.cancel_target(&PendingLaunchTarget::Skill("triage".to_owned()));

        gate.wait();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut settled = Vec::new();
        while Instant::now() < deadline && settled.len() < 2 {
            settled.extend(table.poll_ready());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(settled.len(), 2);
        assert!(!table.has_pending());
        table.cancel_all();
    }
}
