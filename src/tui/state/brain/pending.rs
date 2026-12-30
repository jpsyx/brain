//! Generation-scoped table of in-flight manual and skill launch preparations
//! owned by `BrainPanelState`.

pub(crate) mod retired;
mod skill;

use std::collections::BTreeMap;
use std::time::Instant;

use crate::agent::{
    AgentController, AgentError, CancelToken, LaunchRequest, PendingLaunch, PreparedLaunch,
    ReadinessState, ReadinessTracker,
};
use crate::skill_session::{SkillSessionKey, SkillSessionSpec};
use crate::tui::app_manual_session::ManualLaunchTarget;
pub(crate) use retired::{
    AdditionalRetireKind, DeferredAdditionalRetire, DeferredManualCleanup, ManualCleanupKind,
    RetainedFailedController, RetiredWorkers,
};

/// Logical target for an in-flight background preparation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PendingLaunchTarget {
    Main,
    Additional(String),
    Skill(SkillSessionKey),
}

/// Prepared manual-session payload handed back from the worker thread to the
/// owning TUI thread for final SQLite claim/registration and spawn issuance.
pub(crate) struct SettledManualLaunch {
    pub(crate) handle: crate::tui::model::SessionHandle,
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
/// owning TUI thread for spawn issuance against its original admission.
pub(crate) struct SettledSkillLaunch {
    pub(crate) handle: crate::tui::model::SessionHandle,
    pub(crate) spec: SkillSessionSpec,
    pub(crate) token: String,
    pub(crate) focus: bool,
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

/// Explicit per-generation readiness disposition for Main's request queue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MainReadiness {
    #[default]
    NotRequired,
    Pending {
        generation: u64,
        before_first_turn: bool,
    },
    Ready {
        generation: u64,
    },
    Failed {
        generation: u64,
    },
}

/// Holds at most one active `PendingLaunch` per target, fencing drained
/// outcomes by exact generation and retaining canceled workers and failed-
/// shutdown controllers without blocking the UI thread.
#[derive(Default)]
pub(crate) struct PendingLaunchTable {
    entries: BTreeMap<PendingLaunchTarget, PendingLaunch<PendingLaunchOutcome>>,
    issued: Vec<crate::tui::app_manual_session::ManualSpawn>,
    issued_skills: Vec<crate::tui::app_skill_session::SkillSpawn>,
    shutdown_started: bool,
    authorized: BTreeMap<PendingLaunchTarget, u64>,
    readiness: BTreeMap<PendingLaunchTarget, (u64, ReadinessTracker)>,
    main_readiness: MainReadiness,
    retired_workers: RetiredWorkers,
    retained_failed: Vec<RetainedFailedController>,
    deferred_main_retire: Option<crate::tui::app_manual_session::MainRetirement>,
    deferred_additional_retires: BTreeMap<String, DeferredAdditionalRetire>,
    pending_skill_tokens: BTreeMap<SkillSessionKey, String>,
    #[cfg(test)]
    async_workers_for_test: bool,
}

impl PendingLaunchTable {
    pub(in crate::tui) fn record_pending_skill_token(
        &mut self,
        key: SkillSessionKey,
        token: String,
    ) {
        self.pending_skill_tokens.insert(key, token);
    }

    pub(in crate::tui) fn take_pending_skill_token(
        &mut self,
        key: SkillSessionKey,
    ) -> Option<String> {
        self.pending_skill_tokens.remove(&key)
    }

    pub(in crate::tui) fn set_deferred_main_retire(
        &mut self,
        reason: crate::tui::app_manual_session::MainRetirement,
    ) {
        self.deferred_main_retire = Some(reason);
    }

    #[must_use]
    pub(in crate::tui) const fn has_deferred_main_retire(&self) -> bool {
        self.deferred_main_retire.is_some()
    }

    pub(in crate::tui) const fn take_deferred_main_retire(
        &mut self,
    ) -> Option<crate::tui::app_manual_session::MainRetirement> {
        self.deferred_main_retire.take()
    }

    pub(in crate::tui) fn set_deferred_additional_retire(
        &mut self,
        deferred: DeferredAdditionalRetire,
    ) {
        self.deferred_additional_retires
            .insert(deferred.manual_id.as_str().to_owned(), deferred);
    }

    #[must_use]
    pub(in crate::tui) fn has_deferred_additional_retire(&self, manual_id: &str) -> bool {
        self.deferred_additional_retires.contains_key(manual_id)
    }

    pub(in crate::tui) fn take_deferred_additional_retire(
        &mut self,
        manual_id: &str,
    ) -> Option<DeferredAdditionalRetire> {
        self.deferred_additional_retires.remove(manual_id)
    }

    #[must_use]
    pub(in crate::tui) fn deferred_additional_retire_keys(&self) -> Vec<String> {
        self.deferred_additional_retires.keys().cloned().collect()
    }
    #[cfg(test)]
    pub(crate) const fn deterministic_drain(&self) -> bool {
        !self.async_workers_for_test
    }

    #[cfg(test)]
    pub(crate) const fn set_async_workers_for_test(&mut self) {
        self.async_workers_for_test = true;
    }

    /// Check whether `target` can be scheduled now. Returns `Ok(Some(gen))`
    /// when an in-flight Main launch already exists and should be coalesced,
    /// `Ok(None)` when a new generation can be allocated, or `Err` when
    /// scheduling is currently refused.
    pub(crate) fn preflight_schedule(
        &mut self,
        target: &PendingLaunchTarget,
    ) -> Result<Option<u64>, AgentError> {
        self.retired_workers.drain_finished();
        let deferred_pending = match target {
            PendingLaunchTarget::Main => self.deferred_main_retire.is_some(),
            PendingLaunchTarget::Additional(id) => self.deferred_additional_retires.contains_key(id),
            PendingLaunchTarget::Skill(_) => false,
        };
        if let Some(entry) = self.issued.iter().find(|entry| entry.target == *target) {
            if *target == PendingLaunchTarget::Main && self.is_authorized(target, entry.generation)
            {
                return Ok(Some(entry.generation));
            }
            return Err(AgentError::Frontend(
                "a launch for this session is already in progress".to_owned(),
            ));
        }
        if self
            .issued_skills
            .iter()
            .any(|entry| entry.target == *target)
        {
            return Err(AgentError::Frontend(
                "a launch for this session is already in progress".to_owned(),
            ));
        }
        if self.has_retained_failed(target) || deferred_pending {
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
        if *target == PendingLaunchTarget::Main
            && let Some(existing) = self.entries.get(&PendingLaunchTarget::Main)
        {
            return Ok(Some(existing.generation()));
        }
        if self.entries.contains_key(target) {
            return Err(AgentError::Frontend(
                "a launch for this session is already in progress".to_owned(),
            ));
        }
        Ok(None)
    }

    pub(crate) fn schedule_with_generation(
        &mut self,
        target: PendingLaunchTarget,
        generation: u64,
        task: impl FnOnce(CancelToken) -> Result<PendingLaunchOutcome, AgentError> + Send + 'static,
    ) {
        if target == PendingLaunchTarget::Main {
            self.main_readiness = MainReadiness::NotRequired;
        }
        self.readiness.remove(&target);
        self.authorized.insert(target.clone(), generation);
        let pending = PendingLaunch::spawn(generation, CancelToken::new(), task);
        self.entries.insert(target, pending);
    }

    #[must_use]
    pub(crate) fn is_authorized(&self, target: &PendingLaunchTarget, generation: u64) -> bool {
        self.authorized.get(target).copied() == Some(generation)
    }

    fn cancel_main_reopen(&mut self) {
        if let Some(retirement) = &mut self.deferred_main_retire {
            retirement.cancel_reopen();
        }
    }

    pub(crate) fn cancel_target(&mut self, target: &PendingLaunchTarget) {
        if *target == PendingLaunchTarget::Main {
            self.cancel_main_reopen();
            self.main_readiness = MainReadiness::NotRequired;
        }
        self.authorized.remove(target);
        for entry in &self.issued {
            if entry.target == *target {
                entry.cancel();
            }
        }
        for entry in &self.issued_skills {
            if entry.target == *target {
                entry.cancel();
            }
        }
        if let Some(mut pending) = self.entries.remove(target) {
            pending.cancel();
            if let Some(worker) = pending.take_worker() {
                self.retired_workers.push(worker);
            }
        }
        self.readiness.remove(target);
        self.retired_workers.drain_finished();
    }

    /// Return the exact slots to retire before joining any workers. Issued
    /// tokens stay in the table for comparison until checked shutdown succeeds.
    pub(crate) fn cancel_all(&mut self) -> Vec<String> {
        let mut tokens = Vec::new();
        self.shutdown_started = true;
        self.cancel_main_reopen();
        self.main_readiness = MainReadiness::NotRequired;
        self.authorized.clear();
        for entry in &self.issued {
            entry.cancel();
        }
        for entry in &self.issued_skills {
            entry.cancel();
            tokens.push(entry.token().to_owned());
        }
        for (target, mut pending) in std::mem::take(&mut self.entries) {
            pending.cancel();
            if let PendingLaunchTarget::Skill(key) = target
                && let Some(token) = self.pending_skill_tokens.remove(&key)
            {
                tokens.push(token);
            }
            if let Some(worker) = pending.take_worker() {
                self.retired_workers.push(worker);
            }
        }
        self.readiness.clear();
        self.retired_workers.drain_finished();
        tokens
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
        !self.entries.is_empty() || !self.issued.is_empty() || !self.issued_skills.is_empty()
    }

    #[must_use]
    pub(crate) fn has_retained_cleanups(&self) -> bool {
        !self.retained_failed.is_empty()
            || self.deferred_main_retire.is_some()
            || !self.deferred_additional_retires.is_empty()
    }

    #[must_use]
    pub(crate) fn authorized_generation(&self, target: &PendingLaunchTarget) -> Option<u64> {
        self.authorized.get(target).copied()
    }

    #[must_use]
    pub(crate) const fn main_readiness(&self) -> MainReadiness {
        self.main_readiness
    }

    pub(crate) const fn set_main_readiness(&mut self, disposition: MainReadiness) {
        self.main_readiness = disposition;
    }

    pub(crate) fn track_main_readiness(
        &mut self,
        generation: u64,
        before_first_turn: bool,
        tracker: ReadinessTracker,
    ) {
        self.readiness
            .insert(PendingLaunchTarget::Main, (generation, tracker));
        self.main_readiness = MainReadiness::Pending {
            generation,
            before_first_turn,
        };
    }

    pub(crate) fn track_readiness(
        &mut self,
        target: PendingLaunchTarget,
        generation: u64,
        tracker: ReadinessTracker,
    ) {
        self.readiness.insert(target, (generation, tracker));
    }

    pub(crate) fn clear_readiness(&mut self, target: &PendingLaunchTarget) {
        if *target == PendingLaunchTarget::Main {
            self.main_readiness = MainReadiness::NotRequired;
        }
        self.readiness.remove(target);
    }

    pub(crate) fn arm_readiness_timeout(
        &mut self,
        target: &PendingLaunchTarget,
        generation: u64,
        now: Instant,
    ) {
        if let Some((tracked_gen, tracker)) = self.readiness.get_mut(target)
            && *tracked_gen == generation
        {
            tracker.arm_timeout(now);
        }
    }

    #[must_use]
    pub(crate) fn is_awaiting_readiness(
        &self,
        target: &PendingLaunchTarget,
        generation: u64,
    ) -> bool {
        self.readiness
            .get(target)
            .is_some_and(|(tracked_gen, _)| *tracked_gen == generation)
    }

    pub(crate) fn poll_readiness(
        &mut self,
        now: Instant,
        mut is_alive: impl FnMut(&PendingLaunchTarget) -> bool,
    ) -> Vec<(PendingLaunchTarget, u64, ReadinessState)> {
        let keys: Vec<PendingLaunchTarget> = self.readiness.keys().cloned().collect();
        let mut settled = Vec::new();
        for key in keys {
            let expected_gen = self.readiness.get(&key).map(|(g, _)| *g);
            let still_authorized = match (expected_gen, self.authorized.get(&key).copied()) {
                (Some(g), Some(auth)) => g == auth,
                (Some(0), None) => true,
                _ => false,
            };
            if !still_authorized {
                self.readiness.remove(&key);
                continue;
            }
            let alive = is_alive(&key);
            if let Some((generation, tracker)) = self.readiness.get_mut(&key) {
                let generation = *generation;
                let state = tracker.poll(now, alive);
                if state != ReadinessState::Pending {
                    self.readiness.remove(&key);
                    settled.push((key, generation, state));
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

impl super::BrainPanelState {
    pub(in crate::tui) fn cancel_main_reopen(&mut self) {
        self.pending_launches.cancel_main_reopen();
    }

    #[cfg(test)]
    pub(in crate::tui) fn issued_worker_finished_for_test(
        &self,
        target: &PendingLaunchTarget,
    ) -> bool {
        self.pending_launches
            .issued
            .iter()
            .any(|entry| entry.target == *target && entry.is_finished())
            || self
                .pending_launches
                .issued_skills
                .iter()
                .any(|entry| entry.target == *target && entry.is_finished())
    }

    pub(in crate::tui) fn rename_issued_manual(
        &mut self,
        handle: crate::tui::model::SessionHandle,
        record: &crate::manual_session::ManualSessionRecord,
    ) -> bool {
        let Some(issued) = self.pending_launches.issued.iter_mut().find(|entry| {
            entry.handle() == handle && matches!(&entry.target, PendingLaunchTarget::Additional(id) if id == record.id.as_str())
        }) else {
            return false;
        };
        issued.rename(record);
        true
    }

    pub(in crate::tui) fn closing_manual_spawn(
        &mut self,
        target: &PendingLaunchTarget,
        handle: crate::tui::model::SessionHandle,
    ) -> bool {
        if self
            .pending_launches
            .issued
            .iter()
            .any(|entry| entry.target == *target && entry.handle() == handle)
            || self.pending_launches.retained_failed.iter().any(|entry| {
                entry.target == *target
                    && entry
                        .manual_cleanup
                        .as_ref()
                        .is_some_and(|cleanup| cleanup.handle == handle)
            })
        {
            self.pending_launches.cancel_target(target);
            let _ = self.admissions.mark_closing(handle);
            return true;
        }
        false
    }

    pub(in crate::tui) fn retain_manual_spawn(
        &mut self,
        issued: crate::tui::app_manual_session::ManualSpawn,
    ) {
        self.pending_launches.issued.push(issued);
    }

    pub(in crate::tui) fn superseded_manual_cleanup(
        &self,
        target: &PendingLaunchTarget,
        cleanup: &DeferredManualCleanup,
    ) -> bool {
        use super::admission::AdmissionPhase;
        self.pending_launches.authorized_generation(target)
            .is_some_and(|generation| generation != cleanup.generation)
            || self.admissions.find_by_tab(cleanup.handle.tab).is_some_and(|entry| {
                entry.handle != cleanup.handle
                    // A relaunch intentionally keeps its older, live tab handle.
                    || (cleanup.generation == cleanup.handle.generation
                        && !matches!(entry.phase, AdmissionPhase::Starting | AdmissionPhase::Closing))
            })
    }

    pub(in crate::tui) fn needs_spawn_teardown(&self) -> bool {
        let table = &self.pending_launches;
        !table.issued.is_empty()
            || !table.issued_skills.is_empty()
            || (!table.shutdown_started
                && table
                    .retained_failed
                    .iter()
                    .any(|item| item.manual_cleanup.is_some() || item.skill_cleanup.is_some()))
    }
}

impl crate::tui::App {
    pub(in crate::tui) fn next_manual_spawn(
        &mut self,
        quitting: bool,
    ) -> Option<crate::tui::app_manual_session::ReadyManualSpawn<'_>> {
        let issued = &mut self.brain.pending_launches.issued;
        let index = issued
            .iter()
            .position(|entry| quitting || entry.is_finished())?;
        Some(issued.remove(index).join(self))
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
        table.schedule_with_generation(PendingLaunchTarget::Main, 1, move |_cancel| {
            let _ = rx.recv_timeout(Duration::from_secs(2));
            Ok(PendingLaunchOutcome::Unit)
        });
        assert!(table.has_pending());
        assert!(table.poll_ready().is_empty());

        table.schedule_with_generation(PendingLaunchTarget::Additional("a1".to_owned()), 2, |_| {
            Ok(PendingLaunchOutcome::Unit)
        });
        table.schedule_with_generation(
            PendingLaunchTarget::Skill(SkillSessionKey::DailyTriage),
            3,
            |_| Ok(PendingLaunchOutcome::Unit),
        );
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

    #[test]
    fn readiness_tracking_fences_exact_generation_and_rejects_unauthorized_non_zero_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let mut table = PendingLaunchTable::default();
        let now = Instant::now();

        // Non-zero generation with no matching `authorized` entry must be fenced out.
        table.track_readiness(
            PendingLaunchTarget::Main,
            7,
            ReadinessTracker::new(now, crate::agent::AgentKind::Claude, tmp.path().to_path_buf()),
        );
        assert!(table.is_awaiting_readiness(&PendingLaunchTarget::Main, 7));
        assert!(!table.is_awaiting_readiness(&PendingLaunchTarget::Main, 8));
        assert!(
            table
                .poll_readiness(now + Duration::from_secs(91), |_| true)
                .is_empty(),
            "unauthorized non-zero generation must be pruned rather than settled"
        );
        assert!(!table.is_awaiting_readiness(&PendingLaunchTarget::Main, 7));

        // Authorized generation settles with its exact generation ID.
        table.schedule_with_generation(PendingLaunchTarget::Main, 9, |_| {
            Ok(PendingLaunchOutcome::Unit)
        });
        table.track_readiness(
            PendingLaunchTarget::Main,
            9,
            ReadinessTracker::new(now, crate::agent::AgentKind::Claude, tmp.path().to_path_buf()),
        );
        assert!(table.is_awaiting_readiness(&PendingLaunchTarget::Main, 9));
        let settled = table.poll_readiness(now + Duration::from_secs(91), |_| true);
        assert_eq!(
            settled,
            vec![(PendingLaunchTarget::Main, 9, ReadinessState::TimedOut)]
        );
    }
}
