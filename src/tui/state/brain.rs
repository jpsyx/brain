use crate::actor::ActorContext;
#[cfg(test)]
use crate::agent::AgentTransport;
use crate::agent::{AgentController, AgentError};
use crate::manual_session::{ManualSessionId, ManualSessionRecord};
use crate::skill_session::SkillSessionKey;
use crate::tui::model::{BrainTab, Panel, SessionHandle, SessionTabId};

pub(crate) mod admission;
#[cfg(test)]
pub(super) mod exhausted_tab_ids;
mod pending;
mod pending_skills;
pub(crate) mod projection;
mod receiver;
pub(crate) mod requests;
pub(crate) mod retry;
#[cfg(test)]
mod selection_tests;
mod sessions;
mod stopping;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeferredFocus {
    pub(crate) prev_selection: Option<SessionHandle>,
    pub(crate) prev_focus: Panel,
    pub(crate) nav_revision: u64,
}

pub(crate) use pending::{
    AdditionalRetireKind, DeferredAdditionalRetire, DeferredManualCleanup, ManualCleanupKind,
    PendingLaunchOutcome, PendingLaunchTarget, RetainedFailedController, SettledManualLaunch,
    SettledPendingLaunch, SettledSkillLaunch,
};

use sessions::SessionTabs;
pub(crate) use sessions::{
    CloseTarget, ManualSessionObservation, ManualSessionTabIdExhausted, RECEIVER_CLOSE_WARNING,
    ReceiverRunObservation, ReceiverRunPoll, ReceiverRunPollError, ReceiverRunReservation,
    ReceiverRunTabError, RemovedReceiverRun, RemovedSkillSession, SessionCloseEntry,
    SessionPaletteEntry, SessionRenameEntry, SkillSessionObservation,
};
#[cfg(test)]
pub(crate) use sessions::{RemovedManualSession, SkillSessionTabIdExhausted};

pub(crate) struct BrainPanelStateInit {
    pub(crate) instance: String,
    pub(crate) manual_sessions: Vec<ManualSessionRecord>,
    pub(crate) interactive_actor: ActorContext,
    pub(crate) configured_skill_sessions: Option<serde_json::Value>,
    pub(crate) no_manual_sessions: bool,
}

pub(crate) struct BrainPanelState {
    main: Option<AgentController>,
    refused_stops: Vec<stopping::RefusedStop>,
    brain_turn_active: bool,
    admissions: admission::AdmissionRegistry,
    session_tabs: SessionTabs,
    deferred_focus: std::collections::BTreeMap<pending::PendingLaunchTarget, DeferredFocus>,
    configured_skill_sessions: Option<serde_json::Value>,
    pending_skills: pending_skills::PendingSkillQueue,
    pending_launches: pending::PendingLaunchTable,
    main_manual_session_id: ManualSessionId,
    main_history: crate::tui::app_manual_session::MainHistoryState,
    main_requests: requests::MainRequestQueue,
    failed_sessions: retry::FailedSessionRegistry,
    manual_sessions_to_restore: Option<Vec<ManualSessionRecord>>,
    interactive_actor: ActorContext,
    interactive_response_id: Option<String>,
    interactive_agent_session_id: Option<String>,
    resume_refusals: crate::tui::app_brain::launch::arrival::ResumeRefusals,
    session_actor: Option<ActorContext>,
    #[cfg(test)]
    brain_transport_override: std::collections::VecDeque<Box<dyn AgentTransport>>,
    #[cfg(test)]
    manual_transport_override: std::collections::VecDeque<Box<dyn AgentTransport>>,
    #[cfg(test)]
    session_done_url_override: Option<String>,
    #[cfg(test)]
    session_transport_override: Option<Box<dyn AgentTransport>>,
    #[cfg(test)]
    receiver_transport_override: Option<Box<dyn AgentTransport>>,
}

impl BrainPanelState {
    pub(crate) fn new(init: BrainPanelStateInit) -> Self {
        let main_manual_session_id = init
            .manual_sessions
            .iter()
            .find(|record| record.role == crate::manual_session::ManualSessionRole::Main)
            .map_or_else(
                || ManualSessionId::parse(&init.instance).unwrap_or_default(),
                |record| record.id.clone(),
            );
        Self {
            main: None,
            refused_stops: Vec::new(),
            brain_turn_active: false,
            admissions: admission::AdmissionRegistry::new(),
            session_tabs: SessionTabs::default(),
            deferred_focus: std::collections::BTreeMap::new(),
            configured_skill_sessions: init.configured_skill_sessions,
            pending_skills: pending_skills::PendingSkillQueue::new(),
            pending_launches: pending::PendingLaunchTable::default(),
            main_manual_session_id,
            main_history: crate::tui::app_manual_session::MainHistoryState::FirstAdoption,
            main_requests: requests::MainRequestQueue::default(),
            failed_sessions: retry::FailedSessionRegistry::default(),
            manual_sessions_to_restore: (!init.no_manual_sessions).then_some(init.manual_sessions),
            interactive_actor: init.interactive_actor,
            interactive_response_id: None,
            interactive_agent_session_id: None,
            resume_refusals: crate::tui::app_brain::launch::arrival::ResumeRefusals::default(),
            session_actor: None,
            #[cfg(test)]
            brain_transport_override: std::collections::VecDeque::new(),
            #[cfg(test)]
            manual_transport_override: std::collections::VecDeque::new(),
            #[cfg(test)]
            session_done_url_override: None,
            #[cfg(test)]
            session_transport_override: None,
            #[cfg(test)]
            receiver_transport_override: None,
        }
    }

    #[must_use]
    pub(crate) fn main_controller(&self) -> Option<&AgentController> {
        self.main.as_ref()
    }

    #[must_use]
    pub(crate) fn main_controller_mut(&mut self) -> Option<&mut AgentController> {
        self.main.as_mut()
    }

    #[must_use]
    pub(crate) const fn admissions(&self) -> &admission::AdmissionRegistry {
        &self.admissions
    }

    #[must_use]
    pub(crate) const fn admissions_mut(&mut self) -> &mut admission::AdmissionRegistry {
        &mut self.admissions
    }

    pub(crate) fn record_deferred_focus(
        &mut self,
        target: pending::PendingLaunchTarget,
        deferred: DeferredFocus,
    ) {
        self.deferred_focus.insert(target, deferred);
    }

    pub(crate) fn take_deferred_focus(
        &mut self,
        target: &pending::PendingLaunchTarget,
    ) -> Option<DeferredFocus> {
        self.deferred_focus.remove(target)
    }

    #[cfg(test)]
    pub(crate) fn schedule_pending_launch(
        &mut self,
        target: pending::PendingLaunchTarget,
        task: impl FnOnce(
            crate::agent::CancelToken,
        ) -> Result<pending::PendingLaunchOutcome, crate::agent::AgentError>
        + Send
        + 'static,
    ) -> Result<u64, AgentError> {
        if let Some(existing) = self.pending_launches.preflight_schedule(&target)? {
            return Ok(existing);
        }
        let generation = self
            .admissions
            .allocate_generation()
            .map_err(|_| AgentError::Frontend("launch generation exhausted".to_owned()))?;
        self.pending_launches
            .schedule_with_generation(target, generation, task);
        Ok(generation)
    }

    pub(crate) fn schedule_admitted_pending_launch(
        &mut self,
        target: pending::PendingLaunchTarget,
        generation: u64,
        task: impl FnOnce(
            crate::agent::CancelToken,
        ) -> Result<pending::PendingLaunchOutcome, crate::agent::AgentError>
        + Send
        + 'static,
    ) -> Result<u64, AgentError> {
        if let Some(existing) = self.pending_launches.preflight_schedule(&target)? {
            return Ok(existing);
        }
        self.pending_launches
            .schedule_with_generation(target, generation, task);
        Ok(generation)
    }

    pub(crate) fn preflight_pending_launch(
        &mut self,
        target: &pending::PendingLaunchTarget,
    ) -> Result<Option<u64>, AgentError> {
        if self.refused_stops.iter().any(|stop| stop.is_target(target)) {
            return Err(AgentError::Frontend("Session is still closing".to_owned()));
        }
        self.pending_launches.preflight_schedule(target)
    }

    #[must_use]
    pub(crate) fn is_pending_generation_authorized(
        &self,
        target: &pending::PendingLaunchTarget,
        generation: u64,
    ) -> bool {
        self.pending_launches.is_authorized(target, generation)
    }

    #[allow(dead_code)] // Wired into explicit Close in Task 12.
    pub(crate) fn cancel_pending_target(&mut self, target: &pending::PendingLaunchTarget) {
        self.pending_launches.cancel_target(target);
    }

    pub(crate) fn drain_retired_pending_workers(&mut self) {
        self.pending_launches.drain_retired_workers();
    }

    pub(crate) fn retain_failed_controller(&mut self, retained: RetainedFailedController) {
        self.pending_launches.retain_failed(retained);
    }

    #[must_use]
    pub(crate) fn has_retained_cleanups(&self) -> bool {
        self.pending_launches.has_retained_cleanups()
    }

    #[must_use]
    pub(crate) fn has_retained_failed(&self, target: &pending::PendingLaunchTarget) -> bool {
        self.refused_stops.iter().any(|stop| stop.is_target(target))
            || self.pending_launches.has_retained_failed(target)
    }

    pub(crate) fn take_retained_failed_controllers(&mut self) -> Vec<RetainedFailedController> {
        self.pending_launches.take_retained_failed()
    }

    #[cfg(test)]
    pub(crate) const fn set_next_pending_generation_for_test(&mut self, next: u64) {
        self.admissions.set_next_generation_for_test(next);
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn retired_pending_worker_count(&self) -> usize {
        self.pending_launches.retired_worker_count()
    }

    #[must_use]
    pub(crate) fn has_pending_launches(&self) -> bool {
        self.pending_launches.has_pending()
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) const fn deterministic_pending_drain(&self) -> bool {
        self.pending_launches.deterministic_drain()
    }

    #[cfg(test)]
    pub(crate) const fn use_real_async_workers_for_test(&mut self) {
        self.pending_launches.set_async_workers_for_test();
    }

    pub(crate) fn poll_pending_launches(&mut self) -> Vec<pending::SettledPendingLaunch> {
        self.pending_launches.poll_ready()
    }

    pub(crate) fn poll_launch_readiness(
        &mut self,
        now: std::time::Instant,
    ) -> Vec<(
        pending::PendingLaunchTarget,
        u64,
        crate::agent::ReadinessState,
    )> {
        let main_alive = self
            .main
            .as_ref()
            .is_some_and(|controller| controller.is_alive().unwrap_or(false));
        let manual_obs = self.session_tabs.manual_session_observations();
        let skill_obs = self.session_tabs.skill_session_observations();
        let settled = self
            .pending_launches
            .poll_readiness(now, |target| match target {
                pending::PendingLaunchTarget::Main => main_alive,
                pending::PendingLaunchTarget::Additional(id) => manual_obs.iter().any(|obs| {
                    obs.manual_session_id.as_str() == id
                        && obs.exit_observation == crate::agent::ChildExitObservation::Running
                }),
                pending::PendingLaunchTarget::Skill(key) => {
                    skill_obs.iter().any(|obs| obs.key == *key && !obs.exited)
                }
            });
        let live_main_gen = self
            .admissions
            .handle_for_tab(BrainTab::Main)
            .map(|handle| handle.generation);
        let mut active = Vec::with_capacity(settled.len());
        for (target, generation, state) in settled {
            if target == pending::PendingLaunchTarget::Main {
                if live_main_gen != Some(generation) {
                    continue;
                }
                match state {
                    crate::agent::ReadinessState::Ready => {
                        self.pending_launches
                            .set_main_readiness(pending::MainReadiness::Ready { generation });
                    }
                    crate::agent::ReadinessState::TimedOut
                    | crate::agent::ReadinessState::ExitedBeforeReady => {
                        self.pending_launches
                            .set_main_readiness(pending::MainReadiness::Failed { generation });
                    }
                    crate::agent::ReadinessState::Pending => {}
                }
            }
            active.push((target, generation, state));
        }
        active
    }

    pub(crate) fn cancel_pending_launch(&mut self, target: &pending::PendingLaunchTarget) {
        self.pending_launches.cancel_target(target);
    }

    pub(crate) fn cancel_all_pending_launches(&mut self) -> Vec<String> {
        self.pending_launches.cancel_all()
    }

    #[cfg(test)]
    pub(crate) fn install_main(&mut self, controller: AgentController) {
        self.install_main_with_readiness(controller, std::time::Instant::now(), false);
    }

    pub(crate) fn install_main_with_readiness(
        &mut self,
        controller: AgentController,
        now: std::time::Instant,
        prompt_started_turn: bool,
    ) {
        let handle = if let Some(existing) = self
            .admissions
            .find_by_kind(&admission::AdmissionKind::Main)
        {
            existing.handle
        } else {
            self.admissions
                .admit_main("Brain")
                .expect("main admission must succeed when installing controller")
        };
        let _ = self.admissions.mark_live(handle);
        if let Some(lifecycle_dir) = controller.active_lifecycle_dir() {
            let before_first_turn =
                crate::agent::launch_ready_before_first_turn(controller.frontend_kind());
            let tracker = if before_first_turn || prompt_started_turn {
                crate::agent::ReadinessTracker::new(
                    now,
                    controller.frontend_kind(),
                    lifecycle_dir.to_path_buf(),
                )
            } else {
                crate::agent::ReadinessTracker::new_deferred(
                    controller.frontend_kind(),
                    lifecycle_dir.to_path_buf(),
                )
            };
            self.pending_launches.track_main_readiness(
                handle.generation,
                before_first_turn,
                tracker,
            );
        } else {
            self.pending_launches
                .clear_readiness(&pending::PendingLaunchTarget::Main);
        }
        self.session_actor = Some(controller.actor().clone());
        self.main = Some(controller);
        self.brain_turn_active = false;
    }

    pub(crate) fn take_main(&mut self) -> Option<AgentController> {
        self.pending_launches
            .cancel_target(&pending::PendingLaunchTarget::Main);
        if let Some(handle) = self.admissions.handle_for_tab(BrainTab::Main) {
            self.admissions.remove(handle);
        }
        self.session_actor = None;
        self.brain_turn_active = false;
        self.main.take()
    }

    /// Take the Main controller without removing its `AdmissionPhase::Closing`
    /// entry so failed-shutdown retention keeps `is_main_closing()` true.
    pub(in crate::tui) fn take_main_controller_only(&mut self) -> Option<AgentController> {
        self.session_actor = None;
        self.brain_turn_active = false;
        self.main.take()
    }

    #[must_use]
    pub(crate) const fn turn_active(&self) -> bool {
        self.brain_turn_active
    }

    #[must_use]
    pub(crate) fn should_wait_for_main_readiness(&self) -> bool {
        let Some(handle) = self.admissions.handle_for_tab(BrainTab::Main) else {
            return false;
        };
        match self.pending_launches.main_readiness() {
            pending::MainReadiness::Pending {
                generation,
                before_first_turn,
            } if generation == handle.generation => {
                (before_first_turn || self.brain_turn_active)
                    && self
                        .pending_launches
                        .is_awaiting_readiness(&pending::PendingLaunchTarget::Main, generation)
            }
            _ => false,
        }
    }

    #[must_use]
    pub(crate) fn is_main_readiness_failed(&self, generation: u64) -> bool {
        self.pending_launches.main_readiness() == pending::MainReadiness::Failed { generation }
    }

    pub(crate) fn arm_main_readiness_timeout(&mut self, now: std::time::Instant) {
        if let Some(handle) = self.admissions.handle_for_tab(BrainTab::Main) {
            self.pending_launches.arm_readiness_timeout(
                &pending::PendingLaunchTarget::Main,
                handle.generation,
                now,
            );
        }
    }

    pub(crate) fn arm_manual_readiness_timeout(
        &mut self,
        manual_id: &ManualSessionId,
        now: std::time::Instant,
    ) {
        let target = pending::PendingLaunchTarget::Additional(manual_id.as_str().to_owned());
        if let Some(generation) = self.pending_launches.authorized_generation(&target) {
            self.pending_launches
                .arm_readiness_timeout(&target, generation, now);
        }
    }

    pub(crate) const fn mark_turn_started(&mut self) {
        self.brain_turn_active = true;
    }

    #[must_use]
    pub(crate) fn instance(&self) -> &str {
        self.main_manual_session_id.as_str()
    }

    pub(crate) const fn main_manual_session_id(&self) -> &ManualSessionId {
        &self.main_manual_session_id
    }

    pub(crate) const fn main_history(&self) -> &crate::tui::app_manual_session::MainHistoryState {
        &self.main_history
    }

    pub(crate) fn set_main_history(
        &mut self,
        history: crate::tui::app_manual_session::MainHistoryState,
    ) {
        self.main_history = history;
    }

    pub(crate) fn enqueue_main_request(
        &mut self,
        generation: u64,
        payload: &str,
    ) -> Result<u64, &'static str> {
        self.main_requests.enqueue(generation, payload)
    }

    pub(crate) fn pop_next_main_request(
        &mut self,
        generation: u64,
    ) -> Option<requests::MainRequest> {
        self.main_requests.pop_next_for_generation(generation)
    }

    pub(crate) const fn record_main_request_disposition(
        &mut self,
        sequence_id: u64,
        disposition: requests::Submission,
    ) {
        self.main_requests
            .record_disposition(sequence_id, disposition);
    }

    pub(crate) fn discard_main_requests(&mut self) -> usize {
        self.main_requests.discard_all()
    }

    #[must_use]
    pub(crate) fn is_main_closing(&self) -> bool {
        self.admissions
            .find_by_tab(BrainTab::Main)
            .is_some_and(|entry| entry.phase == admission::AdmissionPhase::Closing)
    }

    pub(crate) fn record_pending_skill_token(&mut self, key: SkillSessionKey, token: String) {
        self.pending_launches.record_pending_skill_token(key, token);
    }

    pub(crate) fn take_pending_skill_token(&mut self, key: SkillSessionKey) -> Option<String> {
        self.pending_launches.take_pending_skill_token(key)
    }

    /// Manual session IDs currently owned by this TUI process (live or closing
    /// Main or Additional tabs plus a reserved closed Main), excluding
    /// `AdmissionPhase::Starting` entries that have not yet registered or
    /// claimed a SQLite lock and any target whose child controller is still
    /// unstopped.
    #[must_use]
    pub(crate) fn owned_manual_session_ids(&self) -> Vec<ManualSessionId> {
        let mut ids = Vec::new();
        let main_unstopped = self.has_retained_failed(&pending::PendingLaunchTarget::Main);
        let main_owned = !main_unstopped
            && (self.main.is_some()
                || self
                    .admissions
                    .find_by_tab(BrainTab::Main)
                    .is_some_and(|entry| {
                        !matches!(
                            entry.phase,
                            admission::AdmissionPhase::Starting
                                | admission::AdmissionPhase::Stopped
                        )
                    })
                || matches!(
                    self.main_history,
                    crate::tui::app_manual_session::MainHistoryState::Reserved(_)
                ));
        if main_owned {
            ids.push(self.main_manual_session_id.clone());
        }
        for entry in self.admissions.entries() {
            if entry.phase != admission::AdmissionPhase::Starting
                && let admission::AdmissionKind::Manual(id) = &entry.kind
                && !self.has_retained_failed(&pending::PendingLaunchTarget::Additional(
                    id.as_str().to_owned(),
                ))
                && !ids.contains(id)
            {
                ids.push(id.clone());
            }
        }
        for obs in self.session_tabs.manual_session_observations() {
            if !self.has_retained_failed(&pending::PendingLaunchTarget::Additional(
                obs.manual_session_id.as_str().to_owned(),
            )) && !ids.contains(&obs.manual_session_id)
            {
                ids.push(obs.manual_session_id);
            }
        }
        ids
    }

    pub(crate) fn take_manual_sessions_to_restore(&mut self) -> Option<Vec<ManualSessionRecord>> {
        self.manual_sessions_to_restore.take()
    }

    #[must_use]
    pub(crate) const fn interactive_actor(&self) -> &ActorContext {
        &self.interactive_actor
    }

    pub(crate) fn begin_interactive_session_launch(&mut self) {
        self.interactive_response_id = None;
        self.interactive_agent_session_id = None;
    }

    pub(crate) fn record_interactive_session_started(
        &mut self,
        response_id: String,
        agent_session_id: String,
    ) {
        self.interactive_response_id = Some(response_id);
        self.interactive_agent_session_id = Some(agent_session_id);
    }

    pub(crate) fn record_interactive_session_launch_failed(&mut self) {
        self.interactive_response_id = None;
        self.interactive_agent_session_id = None;
    }

    #[must_use]
    pub(crate) fn main_completion_to_clear(&self) -> Option<&str> {
        self.interactive_response_id.as_deref()
    }

    pub(crate) fn record_interactive_agent_session(&mut self, session_id: String) {
        self.interactive_agent_session_id = Some(session_id);
    }

    pub(crate) fn arm_main_startup(&mut self, resumed: Option<String>, now: std::time::Instant) {
        self.resume_refusals.arm(resumed, now);
    }

    pub(crate) fn main_exit_decision(
        &mut self,
        observation: crate::agent::ChildExitObservation,
        now: std::time::Instant,
    ) -> Option<crate::tui::app_brain::launch::arrival::ExitedPanel> {
        self.resume_refusals.observe(observation, now)
    }

    pub(in crate::tui) fn set_deferred_main_retire(
        &mut self,
        reason: crate::tui::app_manual_session::MainRetirement,
    ) {
        self.pending_launches.set_deferred_main_retire(reason);
    }

    #[must_use]
    pub(in crate::tui) const fn has_deferred_main_retire(&self) -> bool {
        self.pending_launches.has_deferred_main_retire()
    }

    pub(in crate::tui) const fn take_deferred_main_retire(
        &mut self,
    ) -> Option<crate::tui::app_manual_session::MainRetirement> {
        self.pending_launches.take_deferred_main_retire()
    }

    pub(in crate::tui) fn set_deferred_additional_retire(
        &mut self,
        deferred: DeferredAdditionalRetire,
    ) {
        self.pending_launches
            .set_deferred_additional_retire(deferred);
    }

    #[must_use]
    pub(in crate::tui) fn has_deferred_additional_retire(&self, manual_id: &str) -> bool {
        self.pending_launches
            .has_deferred_additional_retire(manual_id)
    }

    pub(in crate::tui) fn take_deferred_additional_retire(
        &mut self,
        manual_id: &str,
    ) -> Option<DeferredAdditionalRetire> {
        self.pending_launches
            .take_deferred_additional_retire(manual_id)
    }

    #[must_use]
    pub(in crate::tui) fn deferred_additional_retire_keys(&self) -> Vec<String> {
        self.pending_launches.deferred_additional_retire_keys()
    }

    pub(crate) const fn mark_resume_submission_sent(&mut self) {
        self.resume_refusals.mark_submission_sent();
    }

    pub(crate) fn disarm_resume_arrival(&mut self) {
        self.resume_refusals.disarm();
    }

    /// Never offer this id again for the rest of the run.
    pub(crate) fn refuse_resume_id(&mut self, session_id: String) {
        self.resume_refusals.refuse(session_id);
    }

    #[must_use]
    pub(crate) fn resume_was_refused(&self, session_id: &str) -> bool {
        self.resume_refusals.was_refused(session_id)
    }

    #[must_use]
    #[cfg(test)]
    pub(crate) fn interactive_response_id(&self) -> Option<&str> {
        self.interactive_response_id.as_deref()
    }

    #[must_use]
    #[cfg(test)]
    pub(crate) fn interactive_agent_session_id(&self) -> Option<&str> {
        self.interactive_agent_session_id.as_deref()
    }

    #[cfg(test)]
    pub(crate) fn record_interactive_session(
        &mut self,
        response_id: String,
        agent_session_id: String,
    ) {
        self.record_interactive_session_started(response_id, agent_session_id);
    }

    #[must_use]
    #[cfg(test)]
    pub(crate) const fn session_actor(&self) -> Option<&ActorContext> {
        self.session_actor.as_ref()
    }

    pub(crate) fn clear_session(&mut self) {
        self.session_actor = None;
        self.brain_turn_active = false;
    }

    #[must_use]
    pub(crate) fn configured_skill_sessions(&self) -> Option<&serde_json::Value> {
        self.configured_skill_sessions.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn set_configured_skill_sessions(&mut self, configured: serde_json::Value) {
        self.configured_skill_sessions = Some(configured);
    }

    #[must_use]
    pub(crate) fn any_panel_visible(&self) -> bool {
        !self.admissions.entries().is_empty()
    }

    #[must_use]
    pub(crate) fn projected_tabs(&self) -> Vec<projection::ProjectedTab> {
        projection::project_tabs(&self.admissions)
    }

    #[must_use]
    pub(crate) fn projected_handles(&self) -> Vec<SessionHandle> {
        projection::project_handles(&self.admissions)
    }

    #[must_use]
    pub(crate) fn active_phase(&self, tab: BrainTab) -> Option<admission::AdmissionPhase> {
        self.admissions.find_by_tab(tab).map(|entry| entry.phase)
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn session_tab_ids(&self) -> Vec<SessionTabId> {
        self.projected_tabs()
            .into_iter()
            .filter_map(|tab| match tab.handle.tab {
                BrainTab::Session(id) => Some(id),
                BrainTab::Main => None,
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn user_session_rows(&self) -> Vec<SessionPaletteEntry> {
        self.projected_tabs()
            .into_iter()
            .filter_map(|tab| match (&tab.kind, tab.handle.tab) {
                (
                    admission::AdmissionKind::Manual(_) | admission::AdmissionKind::Skill(_),
                    BrainTab::Session(id),
                ) => Some(SessionPaletteEntry::new(id, &tab.title)),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn manual_session_rows(&self) -> Vec<SessionPaletteEntry> {
        self.projected_tabs()
            .into_iter()
            .filter_map(|tab| match (&tab.kind, tab.handle.tab) {
                (admission::AdmissionKind::Manual(_), BrainTab::Session(id)) => {
                    Some(SessionPaletteEntry::new(id, &tab.title))
                }
                _ => None,
            })
            .collect()
    }

    pub(crate) fn rename_session_rows(&self) -> Vec<SessionRenameEntry> {
        let mut rows: Vec<_> = self
            .projected_tabs()
            .into_iter()
            .map(|tab| match tab.handle.tab {
                BrainTab::Main => SessionRenameEntry {
                    id: None,
                    title: crate::manual_session::MAIN_SESSION_TITLE.to_owned(),
                    renameable: false,
                },
                BrainTab::Session(id) => SessionRenameEntry {
                    id: Some(id),
                    title: tab.title,
                    renameable: matches!(tab.kind, admission::AdmissionKind::Manual(_)),
                },
            })
            .collect();
        rows.sort_by_key(|row| !row.renameable);
        rows
    }

    #[must_use]
    pub(crate) fn failed_sessions(&self) -> &retry::FailedSessionRegistry {
        &self.failed_sessions
    }

    pub(crate) fn failed_sessions_mut(&mut self) -> &mut retry::FailedSessionRegistry {
        &mut self.failed_sessions
    }

    #[must_use]
    pub(crate) fn main_admitted(&self) -> bool {
        self.admissions.find_by_tab(BrainTab::Main).is_some()
    }

    /// True while any manual session (Main or Additional, including Starting
    /// or Closing) is admitted.
    #[must_use]
    pub(crate) fn has_open_manual_sessions(&self) -> bool {
        self.projected_tabs().into_iter().any(|tab| {
            matches!(
                tab.kind,
                admission::AdmissionKind::Main | admission::AdmissionKind::Manual(_)
            )
        })
    }

    /// All open non-Main tabs (Manual, Skill, Receiver) in projected strip
    /// order, carrying their actual 1-based slot number for palette `⌥1..9`
    /// hints.
    pub(crate) fn all_open_session_rows(&self) -> Vec<SessionPaletteEntry> {
        self.projected_tabs()
            .into_iter()
            .enumerate()
            .filter_map(|(idx, tab)| match tab.handle.tab {
                BrainTab::Session(id) => {
                    Some(SessionPaletteEntry::with_slot(id, &tab.title, idx + 1))
                }
                BrainTab::Main => None,
            })
            .collect()
    }

    pub(crate) fn close_session_rows(&self) -> Vec<SessionCloseEntry> {
        let mut rows: Vec<SessionCloseEntry> = self
            .projected_tabs()
            .into_iter()
            .enumerate()
            .map(|(index, tab)| {
                let warning = matches!(tab.kind, admission::AdmissionKind::Receiver(_))
                    .then_some(RECEIVER_CLOSE_WARNING);
                SessionCloseEntry {
                    target: CloseTarget::Tab(tab.handle),
                    slot: Some(index + 1),
                    title: tab.title,
                    warning,
                }
            })
            .collect();
        for pending in self.pending_skills.iter() {
            rows.push(SessionCloseEntry {
                target: CloseTarget::Waiting(pending.id),
                slot: None,
                title: pending.spec.title.clone(),
                warning: None,
            });
        }
        rows
    }

    pub(crate) fn add_manual_session_at(
        &mut self,
        record: ManualSessionRecord,
        mut controller: AgentController,
        resumed_session_id: Option<String>,
        now: std::time::Instant,
    ) -> Result<SessionTabId, ManualSessionTabIdExhausted> {
        let target_key = record.id.as_str().to_owned();
        let kind = admission::AdmissionKind::Manual(record.id.clone());
        let handle = if let Some(existing) = self.admissions.find_by_kind(&kind) {
            existing.handle
        } else {
            let Ok(handle) = self
                .admissions
                .admit_session(kind, record.name.as_str().to_owned())
            else {
                let stopped = controller.shutdown_interactive() == Ok(true);
                if !stopped || controller.has_pending_cleanup() {
                    self.pending_launches
                        .retain_failed(RetainedFailedController {
                            target: pending::PendingLaunchTarget::Additional(target_key),
                            controller,
                            manual_cleanup: None,
                            skill_cleanup: None,
                        });
                }
                return Err(ManualSessionTabIdExhausted);
            };
            handle
        };
        let BrainTab::Session(id) = handle.tab else {
            unreachable!("manual session admission always reserves a SessionTabId");
        };
        self.attach_manual_session_at(id, handle, record, controller, resumed_session_id, now);
        Ok(id)
    }

    #[cfg(test)]
    pub(crate) fn add_manual_session(
        &mut self,
        record: ManualSessionRecord,
        controller: AgentController,
        resumed_session_id: Option<String>,
    ) -> Result<SessionTabId, ManualSessionTabIdExhausted> {
        self.add_manual_session_at(
            record,
            controller,
            resumed_session_id,
            std::time::Instant::now(),
        )
    }

    #[cfg(test)]
    pub(crate) fn attach_manual_session(
        &mut self,
        id: SessionTabId,
        handle: SessionHandle,
        record: ManualSessionRecord,
        controller: AgentController,
        resumed_session_id: Option<String>,
    ) {
        self.attach_manual_session_at(
            id,
            handle,
            record,
            controller,
            resumed_session_id,
            std::time::Instant::now(),
        );
    }

    pub(crate) fn attach_manual_session_at(
        &mut self,
        id: SessionTabId,
        handle: SessionHandle,
        record: ManualSessionRecord,
        controller: AgentController,
        resumed_session_id: Option<String>,
        now: std::time::Instant,
    ) {
        let target = pending::PendingLaunchTarget::Additional(record.id.as_str().to_owned());
        let readiness = controller.active_lifecycle_dir().map(|lifecycle_dir| {
            if crate::agent::launch_ready_before_first_turn(controller.frontend_kind()) {
                crate::agent::ReadinessTracker::new(
                    now,
                    controller.frontend_kind(),
                    lifecycle_dir.to_path_buf(),
                )
            } else {
                crate::agent::ReadinessTracker::new_deferred(
                    controller.frontend_kind(),
                    lifecycle_dir.to_path_buf(),
                )
            }
        });
        self.session_tabs
            .attach_manual_session(id, record, controller, resumed_session_id);
        let _ = self.admissions.mark_live(handle);
        if let Some(tracker) = readiness {
            let generation = self
                .pending_launches
                .authorized_generation(&target)
                .unwrap_or(handle.generation);
            self.pending_launches
                .track_readiness(target, generation, tracker);
        } else {
            self.pending_launches.clear_readiness(&target);
        }
    }

    #[cfg(test)]
    pub(crate) fn remove_manual_session(
        &mut self,
        id: SessionTabId,
    ) -> Option<RemovedManualSession> {
        let removed = self.session_tabs.remove_manual_session(id)?;
        self.pending_launches
            .cancel_target(&pending::PendingLaunchTarget::Additional(
                removed.id.as_str().to_owned(),
            ));
        if let Some(handle) = self.admissions.handle_for_tab(BrainTab::Session(id)) {
            self.admissions.remove(handle);
        }
        Some(removed)
    }

    /// Detach an Additional manual controller without removing its
    /// `AdmissionPhase::Closing` entry so failed-shutdown or deferred DB
    /// cleanup keeps sends blocked and retries cleanly.
    pub(in crate::tui) fn take_manual_controller_only(
        &mut self,
        id: SessionTabId,
    ) -> Option<AgentController> {
        self.session_tabs.take_manual_controller_only(id)
    }

    /// Remove an admitted Additional tab once its closing/retirement DB
    /// cleanup has settled cleanly.
    pub(in crate::tui) fn finish_closing_manual_session(
        &mut self,
        id: SessionTabId,
        manual_id: &ManualSessionId,
    ) {
        let _ = self.session_tabs.take_manual_controller_only(id);
        self.pending_launches
            .cancel_target(&pending::PendingLaunchTarget::Additional(
                manual_id.as_str().to_owned(),
            ));
        if let Some(handle) = self.admissions.handle_for_tab(BrainTab::Session(id)) {
            self.admissions.remove(handle);
        }
    }

    pub(crate) fn replace_manual_controller_at(
        &mut self,
        id: SessionTabId,
        record: &ManualSessionRecord,
        controller: AgentController,
        resumed_session_id: Option<String>,
        now: std::time::Instant,
    ) -> anyhow::Result<()> {
        let target = pending::PendingLaunchTarget::Additional(record.id.as_str().to_owned());
        let readiness = controller.active_lifecycle_dir().map(|lifecycle_dir| {
            if crate::agent::launch_ready_before_first_turn(controller.frontend_kind()) {
                crate::agent::ReadinessTracker::new(
                    now,
                    controller.frontend_kind(),
                    lifecycle_dir.to_path_buf(),
                )
            } else {
                crate::agent::ReadinessTracker::new_deferred(
                    controller.frontend_kind(),
                    lifecycle_dir.to_path_buf(),
                )
            }
        });
        self.session_tabs
            .replace_manual_controller(id, record, controller, resumed_session_id)?;
        if let Some(tracker) = readiness {
            let generation = self
                .pending_launches
                .authorized_generation(&target)
                .unwrap_or(0);
            self.pending_launches
                .track_readiness(target, generation, tracker);
        } else {
            self.pending_launches.clear_readiness(&target);
        }
        Ok(())
    }

    pub(crate) fn manual_session_id(&self, id: SessionTabId) -> Option<&ManualSessionId> {
        self.session_tabs.manual_session_id(id).or_else(|| {
            self.admissions
                .find_by_tab(BrainTab::Session(id))
                .and_then(|entry| match &entry.kind {
                    admission::AdmissionKind::Manual(manual_id) => Some(manual_id),
                    _ => None,
                })
        })
    }

    pub(crate) fn rename_manual_session(
        &mut self,
        id: SessionTabId,
        record: &ManualSessionRecord,
    ) -> anyhow::Result<()> {
        if let Some(handle) = self.admissions.handle_for_tab(BrainTab::Session(id)) {
            let _ = self.admissions.rename(handle, record.name.as_str());
            if self.rename_issued_manual(handle, record)
                && self.active_controller(handle.tab).is_none()
            {
                return Ok(());
            }
        }
        if self.active_phase(BrainTab::Session(id)) == Some(admission::AdmissionPhase::Stopped) {
            return Ok(());
        }
        self.session_tabs.rename_manual_session(id, record)
    }

    pub(crate) fn manual_session_observations(&self) -> Vec<ManualSessionObservation> {
        self.session_tabs.manual_session_observations()
    }

    pub(crate) fn record_manual_restore_failed(&mut self, id: SessionTabId) {
        self.session_tabs.record_manual_restore_failed(id);
    }

    pub(crate) fn arm_manual_startup(&mut self, id: SessionTabId, now: std::time::Instant) {
        self.session_tabs.arm_manual_startup(id, now);
    }

    pub(crate) fn manual_exit_decision(
        &mut self,
        observation: &ManualSessionObservation,
        now: std::time::Instant,
    ) -> Option<crate::tui::app_brain::launch::arrival::ExitedPanel> {
        self.session_tabs.manual_exit_decision(observation, now)
    }

    pub(crate) fn is_manual_session_tab(&self, tab: BrainTab) -> bool {
        matches!(
            self.admissions.find_by_tab(tab),
            Some(entry) if matches!(entry.kind, admission::AdmissionKind::Manual(_))
        )
    }

    pub(crate) fn is_receiver_session_tab(&self, tab: BrainTab) -> bool {
        matches!(
            self.admissions.find_by_tab(tab),
            Some(entry) if matches!(entry.kind, admission::AdmissionKind::Receiver(_))
        )
    }

    #[must_use]
    #[allow(dead_code)]
    pub(crate) fn skill_session_tab_ids(&self) -> Vec<SessionTabId> {
        self.session_tabs.skill_session_ids()
    }

    #[must_use]
    pub(crate) fn running_skill_session_keys(&self) -> Vec<SkillSessionKey> {
        self.session_tabs.running_skill_session_keys()
    }

    #[must_use]
    pub(crate) fn skill_session_observations(&self) -> Vec<SkillSessionObservation> {
        self.session_tabs.skill_session_observations()
    }

    /// A running or starting Skill can be focused again. A Closing admission
    /// without an attached controller is projected only for cleanup.
    #[must_use]
    pub(crate) fn skill_session_id(&self, key: SkillSessionKey) -> Option<SessionTabId> {
        self.session_tabs.skill_session_id(key).or_else(|| {
            self.admissions
                .find_by_kind(&admission::AdmissionKind::Skill(key))
                .filter(|entry| entry.phase != admission::AdmissionPhase::Closing)
                .and_then(|entry| match entry.handle.tab {
                    BrainTab::Session(id) => Some(id),
                    BrainTab::Main => None,
                })
        })
    }

    #[must_use]
    pub(crate) fn is_skill_session_tab(&self, tab: BrainTab) -> bool {
        matches!(
            self.admissions.find_by_tab(tab),
            Some(entry) if matches!(entry.kind, admission::AdmissionKind::Skill(_))
        )
    }

    #[must_use]
    #[cfg(test)]
    pub(crate) fn skill_session_token(&self, key: SkillSessionKey) -> Option<String> {
        self.session_tabs.skill_session_token(key)
    }

    #[must_use]
    #[cfg(test)]
    pub(crate) fn has_skill_session(&self, key: SkillSessionKey) -> bool {
        self.skill_session_id(key).is_some()
    }

    #[cfg(test)]
    pub(crate) fn add_skill_session_at(
        &mut self,
        key: SkillSessionKey,
        title: String,
        token: String,
        mut controller: AgentController,
        now: std::time::Instant,
    ) -> Result<SessionTabId, SkillSessionTabIdExhausted> {
        let kind = admission::AdmissionKind::Skill(key);
        let handle = if let Some(existing) = self.admissions.find_by_kind(&kind) {
            existing.handle
        } else {
            let Ok(handle) = self.admissions.admit_session(kind, title.clone()) else {
                let shutdown_failed = controller.shutdown().is_err();
                if shutdown_failed || controller.has_pending_cleanup() {
                    self.pending_launches
                        .retain_failed(RetainedFailedController {
                            target: pending::PendingLaunchTarget::Skill(key),
                            controller,
                            manual_cleanup: None,
                            skill_cleanup: None,
                        });
                }
                return Err(SkillSessionTabIdExhausted);
            };
            handle
        };
        let BrainTab::Session(id) = handle.tab else {
            unreachable!("skill session admission always reserves a SessionTabId");
        };
        self.attach_skill_session_at(handle, key, title, token, controller, now);
        Ok(id)
    }

    #[cfg(test)]
    pub(crate) fn add_skill_session(
        &mut self,
        key: SkillSessionKey,
        title: String,
        token: String,
        controller: AgentController,
    ) -> Result<SessionTabId, SkillSessionTabIdExhausted> {
        self.add_skill_session_at(key, title, token, controller, std::time::Instant::now())
    }

    pub(crate) fn attach_skill_session_at(
        &mut self,
        handle: SessionHandle,
        key: SkillSessionKey,
        title: String,
        token: String,
        controller: AgentController,
        now: std::time::Instant,
    ) {
        let BrainTab::Session(id) = handle.tab else {
            unreachable!("skill session admission always reserves a SessionTabId");
        };
        let target = pending::PendingLaunchTarget::Skill(key);
        let readiness = controller.active_lifecycle_dir().map(|lifecycle_dir| {
            crate::agent::ReadinessTracker::new(
                now,
                controller.frontend_kind(),
                lifecycle_dir.to_path_buf(),
            )
        });
        self.session_tabs
            .attach_skill_session(id, key, title, token, controller);
        let _ = self.admissions.mark_live(handle);
        if let Some(tracker) = readiness {
            let generation = self
                .pending_launches
                .authorized_generation(&target)
                .unwrap_or(handle.generation);
            self.pending_launches
                .track_readiness(target, generation, tracker);
        } else {
            self.pending_launches.clear_readiness(&target);
        }
    }

    pub(crate) fn detach_skill_session(&mut self, id: SessionTabId) -> Option<RemovedSkillSession> {
        let removed = self.session_tabs.remove_skill_session(id)?;
        self.pending_launches
            .cancel_target(&pending::PendingLaunchTarget::Skill(removed.key));
        Some(removed)
    }

    pub(crate) fn remove_skill_session(&mut self, id: SessionTabId) -> Option<RemovedSkillSession> {
        let removed = self.detach_skill_session(id)?;
        if let Some(handle) = self.admissions.handle_for_tab(BrainTab::Session(id)) {
            self.admissions.remove(handle);
        }
        Some(removed)
    }

    #[must_use]
    pub(crate) fn active_controller(&self, tab: BrainTab) -> Option<&AgentController> {
        match tab {
            BrainTab::Session(id) => self.session_tabs.controller(id),
            BrainTab::Main => self.main.as_ref(),
        }
    }

    #[must_use]
    pub(crate) fn active_controller_mut(&mut self, tab: BrainTab) -> Option<&mut AgentController> {
        match tab {
            BrainTab::Session(id) => self.session_tabs.controller_mut(id),
            BrainTab::Main => self.main.as_mut(),
        }
    }

    #[must_use]
    pub(crate) fn active_tab_title(&self, tab: BrainTab) -> Option<&str> {
        match tab {
            BrainTab::Session(id) => self
                .admissions
                .find_by_tab(BrainTab::Session(id))
                .map(|entry| entry.title.as_str()),
            BrainTab::Main => None,
        }
    }

    #[must_use]
    pub(crate) fn tab_titles(&self) -> Vec<String> {
        self.projected_tabs()
            .into_iter()
            .map(|tab| tab.title)
            .collect()
    }

    #[must_use]
    pub(crate) fn live_skill_tokens(&self) -> Vec<String> {
        self.session_tabs.live_skill_tokens()
    }

    pub(crate) fn shutdown_controllers(&mut self) -> Vec<AgentError> {
        self.restore_refused_stops_for_shutdown();
        let mut errors = self.shutdown_detached_refused_stops();
        let main_failed = self.main.as_mut().is_some_and(|controller| {
            let shutdown_err = controller.shutdown().err();
            let pending = controller.has_pending_cleanup();
            if shutdown_err.is_some() || pending {
                if let Some(error) = shutdown_err {
                    errors.push(error);
                } else {
                    errors.push(AgentError::Frontend(
                        "main controller still has pending cleanup after shutdown".to_owned(),
                    ));
                }
                true
            } else {
                false
            }
        });
        if main_failed && let Some(controller) = self.main.take() {
            self.retain_failed_controller(pending::RetainedFailedController {
                target: pending::PendingLaunchTarget::Main,
                controller,
                manual_cleanup: None,
                skill_cleanup: None,
            });
        }
        let (tab_errors, failed_tabs) = self.session_tabs.shutdown_controllers();
        errors.extend(tab_errors);
        for retained in failed_tabs {
            self.retain_failed_controller(retained);
        }
        errors
    }

    #[cfg(test)]
    pub(crate) fn set_main_controller_for_test(&mut self, controller: AgentController) {
        self.main = Some(controller);
    }

    #[cfg(test)]
    pub(super) const fn set_next_session_tab_id(&mut self, next_id: u32) {
        self.admissions.set_next_tab_id_for_test(next_id);
    }

    #[cfg(test)]
    pub(super) const fn next_session_tab_id(&self) -> u32 {
        self.admissions.next_tab_id()
    }

    /// Queue a transport for the next panel launch. Successive calls line up in
    /// order, so a test can drive a launch *and* the relaunch that follows a
    /// refused resume.
    #[cfg(test)]
    pub(crate) fn replace_brain_transport(&mut self, transport: Box<dyn AgentTransport>) {
        self.brain_transport_override.push_back(transport);
    }

    #[cfg(test)]
    pub(crate) fn take_brain_transport(&mut self) -> Option<Box<dyn AgentTransport>> {
        self.brain_transport_override.pop_front()
    }

    #[cfg(test)]
    pub(crate) fn replace_manual_transport(&mut self, transport: Box<dyn AgentTransport>) {
        self.manual_transport_override.push_back(transport);
    }

    #[cfg(test)]
    pub(crate) fn take_manual_transport(&mut self) -> Option<Box<dyn AgentTransport>> {
        self.manual_transport_override.pop_front()
    }

    #[cfg(test)]
    pub(crate) fn replace_session_transport(&mut self, transport: Box<dyn AgentTransport>) {
        self.session_transport_override = Some(transport);
    }

    #[cfg(test)]
    pub(crate) fn take_session_transport(&mut self) -> Option<Box<dyn AgentTransport>> {
        self.session_transport_override.take()
    }

    #[cfg(test)]
    pub(crate) fn replace_receiver_transport(&mut self, transport: Box<dyn AgentTransport>) {
        self.receiver_transport_override = Some(transport);
    }

    #[cfg(test)]
    pub(crate) fn take_receiver_transport(&mut self) -> Option<Box<dyn AgentTransport>> {
        self.receiver_transport_override.take()
    }

    #[cfg(test)]
    pub(crate) fn replace_session_done_url(&mut self, url: String) {
        self.session_done_url_override = Some(url);
    }

    #[cfg(test)]
    pub(crate) fn take_session_done_url(&mut self) -> Option<String> {
        self.session_done_url_override.take()
    }
}

#[cfg(test)]
mod tests;

impl BrainPanelState {
    /// Every tab whose agent runs, with its launch.
    pub(crate) fn watched_launches(&self) -> Vec<(BrainTab, crate::agent::WatchedLaunch)> {
        let main = self.main.iter().map(|main| (BrainTab::Main, main));
        let others = self
            .session_tabs
            .controllers()
            .map(|(id, controller)| (BrainTab::Session(id), controller));
        main.chain(others)
            .filter_map(|(tab, controller)| Some((tab, controller.watched_launch()?)))
            .collect()
    }
}
