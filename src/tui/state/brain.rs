use crate::actor::ActorContext;
#[cfg(test)]
use crate::agent::AgentTransport;
use crate::agent::{AgentController, AgentError};
use crate::manual_session::{ManualSessionId, ManualSessionRecord};
use crate::skill_session::SkillSessionKey;
use crate::tui::model::{BrainTab, SessionTabId};

pub(crate) mod admission;
#[cfg(test)]
pub(super) mod exhausted_tab_ids;
mod pending;
mod pending_skills;
pub(crate) mod projection;
mod receiver;
mod sessions;

pub(crate) use pending::{
    DeferredManualCleanup, ManualCleanupKind, PendingLaunchOutcome, PendingLaunchTarget,
    RetainedFailedController, SettledManualLaunch, SettledPendingLaunch, SettledSkillLaunch,
};

use sessions::SessionTabs;
pub(crate) use sessions::{
    ManualSessionObservation, ManualSessionTabIdExhausted, ReceiverRunObservation, ReceiverRunPoll,
    ReceiverRunPollError, ReceiverRunReservation, ReceiverRunTabError, RemovedManualSession,
    RemovedReceiverRun, RemovedSkillSession, SessionCloseEntry, SessionPaletteEntry,
    SessionRenameEntry, SkillSessionObservation, SkillSessionTabIdExhausted,
};

pub(crate) struct BrainPanelStateInit {
    pub(crate) instance: String,
    pub(crate) manual_sessions: Vec<ManualSessionRecord>,
    pub(crate) interactive_actor: ActorContext,
    pub(crate) configured_skill_sessions: Option<serde_json::Value>,
}

pub(crate) struct BrainPanelState {
    main: Option<AgentController>,
    brain_turn_active: bool,
    admissions: admission::AdmissionRegistry,
    session_tabs: SessionTabs,
    configured_skill_sessions: Option<serde_json::Value>,
    pending_skills: Vec<crate::skill_session::SkillSessionSpec>,
    pending_launches: pending::PendingLaunchTable,
    main_manual_session_id: ManualSessionId,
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
            brain_turn_active: false,
            admissions: admission::AdmissionRegistry::new(),
            session_tabs: SessionTabs::default(),
            configured_skill_sessions: init.configured_skill_sessions,
            pending_skills: Vec::new(),
            pending_launches: pending::PendingLaunchTable::default(),
            main_manual_session_id,
            manual_sessions_to_restore: Some(init.manual_sessions),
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

    #[allow(dead_code)] // Wired into live projection in Tasks 7 and 10.
    #[must_use]
    pub(crate) const fn admissions(&self) -> &admission::AdmissionRegistry {
        &self.admissions
    }

    #[allow(dead_code)] // Wired into live projection in Tasks 7 and 10.
    #[must_use]
    pub(crate) const fn admissions_mut(&mut self) -> &mut admission::AdmissionRegistry {
        &mut self.admissions
    }

    #[must_use]
    pub(crate) const fn next_pending_generation(&self) -> u64 {
        self.pending_launches.next_generation()
    }

    pub(crate) fn schedule_pending_launch(
        &mut self,
        target: pending::PendingLaunchTarget,
        task: impl FnOnce(crate::agent::CancelToken) -> Result<pending::PendingLaunchOutcome, crate::agent::AgentError>
        + Send
        + 'static,
    ) -> Result<u64, AgentError> {
        self.pending_launches.schedule(target, task)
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
        self.pending_launches.has_retained_failed(target)
    }

    pub(crate) fn take_retained_failed_controllers(&mut self) -> Vec<RetainedFailedController> {
        self.pending_launches.take_retained_failed()
    }

    #[cfg(test)]
    pub(crate) const fn set_next_pending_generation_for_test(&mut self, next: u64) {
        self.pending_launches.set_next_generation_for_test(next);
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
    ) -> Vec<(pending::PendingLaunchTarget, crate::agent::ReadinessState)> {
        let main_alive = self
            .main
            .as_ref()
            .is_some_and(|controller| controller.is_alive().unwrap_or(false));
        let manual_obs = self.session_tabs.manual_session_observations();
        let skill_obs = self.session_tabs.skill_session_observations();
        self.pending_launches.poll_readiness(now, |target| match target {
            pending::PendingLaunchTarget::Main => main_alive,
            pending::PendingLaunchTarget::Additional(id) => manual_obs.iter().any(|obs| {
                obs.manual_session_id.as_str() == id
                    && obs.exit_observation == crate::agent::ChildExitObservation::Running
            }),
            pending::PendingLaunchTarget::Skill(key) => skill_obs
                .iter()
                .any(|obs| obs.key == *key && !obs.exited),
        })
    }

    pub(crate) fn cancel_all_pending_launches(&mut self) {
        self.pending_launches.cancel_all();
    }

    pub(crate) fn install_main(&mut self, controller: AgentController) {
        if let Some(lifecycle_dir) = controller.active_lifecycle_dir() {
            let tracker = crate::agent::ReadinessTracker::new(
                std::time::Instant::now(),
                controller.frontend_kind(),
                lifecycle_dir.to_path_buf(),
            );
            self.pending_launches
                .track_readiness(pending::PendingLaunchTarget::Main, tracker);
        }
        self.session_actor = Some(controller.actor().clone());
        self.main = Some(controller);
        self.brain_turn_active = false;
    }

    pub(crate) fn take_main(&mut self) -> Option<AgentController> {
        self.pending_launches
            .cancel_target(&pending::PendingLaunchTarget::Main);
        self.session_actor = None;
        self.brain_turn_active = false;
        self.main.take()
    }

    #[must_use]
    pub(crate) const fn turn_active(&self) -> bool {
        self.brain_turn_active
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
        !self.main_manual_session_id.as_str().is_empty()
    }

    #[must_use]
    pub(crate) fn session_tab_ids(&self) -> Vec<SessionTabId> {
        self.session_tabs.ids()
    }

    pub(crate) fn user_session_rows(&self) -> Vec<SessionPaletteEntry> {
        self.session_tabs.user_session_rows()
    }

    pub(crate) fn manual_session_rows(&self) -> Vec<SessionPaletteEntry> {
        self.session_tabs.manual_session_rows()
    }

    pub(crate) fn rename_session_rows(&self) -> Vec<SessionRenameEntry> {
        let mut rows: Vec<_> = std::iter::once(SessionRenameEntry {
            id: None,
            title: crate::manual_session::MAIN_SESSION_TITLE.to_owned(),
            renameable: false,
        })
        .chain(self.session_tabs.rename_session_rows())
        .collect();
        rows.sort_by_key(|row| !row.renameable);
        rows
    }

    pub(crate) fn close_session_rows(&self) -> Vec<SessionCloseEntry> {
        let mut rows: Vec<_> = std::iter::once(SessionCloseEntry {
            id: None,
            title: crate::manual_session::MAIN_SESSION_TITLE.to_owned(),
            closeable: false,
        })
        .chain(self.session_tabs.close_session_rows())
        .collect();
        rows.sort_by_key(|row| !row.closeable);
        rows
    }

    pub(crate) fn add_manual_session(
        &mut self,
        record: ManualSessionRecord,
        mut controller: AgentController,
        resumed_session_id: Option<String>,
    ) -> Result<SessionTabId, ManualSessionTabIdExhausted> {
        let target_key = record.id.as_str().to_owned();
        if !self.session_tabs.can_allocate() {
            let shutdown_failed = controller.shutdown().is_err();
            if shutdown_failed || controller.has_pending_cleanup() {
                self.pending_launches
                    .retain_failed(RetainedFailedController {
                        target: pending::PendingLaunchTarget::Additional(target_key),
                        controller,
                        manual_cleanup: None,
                    });
            }
            return Err(ManualSessionTabIdExhausted);
        }
        let readiness = controller.active_lifecycle_dir().map(|lifecycle_dir| {
            crate::agent::ReadinessTracker::new(
                std::time::Instant::now(),
                controller.frontend_kind(),
                lifecycle_dir.to_path_buf(),
            )
        });
        let id = self
            .session_tabs
            .add_manual_session(record, controller, resumed_session_id)?;
        if let Some(tracker) = readiness {
            self.pending_launches.track_readiness(
                pending::PendingLaunchTarget::Additional(target_key),
                tracker,
            );
        }
        Ok(id)
    }

    pub(crate) fn remove_manual_session(
        &mut self,
        id: SessionTabId,
    ) -> Option<RemovedManualSession> {
        if let Some(manual_id) = self.session_tabs.manual_session_id(id) {
            let key = manual_id.as_str().to_owned();
            self.pending_launches
                .cancel_target(&pending::PendingLaunchTarget::Additional(key));
        }
        self.session_tabs.remove_manual_session(id)
    }

    pub(crate) fn replace_manual_controller(
        &mut self,
        id: SessionTabId,
        record: &ManualSessionRecord,
        controller: AgentController,
        resumed_session_id: Option<String>,
    ) -> anyhow::Result<()> {
        let readiness = controller.active_lifecycle_dir().map(|lifecycle_dir| {
            crate::agent::ReadinessTracker::new(
                std::time::Instant::now(),
                controller.frontend_kind(),
                lifecycle_dir.to_path_buf(),
            )
        });
        self.session_tabs
            .replace_manual_controller(id, record, controller, resumed_session_id)?;
        if let Some(tracker) = readiness {
            self.pending_launches.track_readiness(
                pending::PendingLaunchTarget::Additional(record.id.as_str().to_owned()),
                tracker,
            );
        }
        Ok(())
    }

    pub(crate) fn manual_session_id(&self, id: SessionTabId) -> Option<&ManualSessionId> {
        self.session_tabs.manual_session_id(id)
    }

    pub(crate) fn rename_manual_session(
        &mut self,
        id: SessionTabId,
        record: &ManualSessionRecord,
    ) -> anyhow::Result<()> {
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
        matches!(tab, BrainTab::Session(id) if self.manual_session_id(id).is_some())
    }

    pub(crate) fn is_receiver_session_tab(&self, tab: BrainTab) -> bool {
        matches!(tab, BrainTab::Session(id) if self.session_tabs.is_receiver_session(id))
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

    #[must_use]
    pub(crate) fn skill_session_id(&self, key: SkillSessionKey) -> Option<SessionTabId> {
        self.session_tabs.skill_session_id(key)
    }

    #[must_use]
    pub(crate) fn is_skill_session_tab(&self, tab: BrainTab) -> bool {
        matches!(tab, BrainTab::Session(id) if self.session_tabs.is_skill_session(id))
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

    pub(crate) fn add_skill_session(
        &mut self,
        key: SkillSessionKey,
        title: String,
        token: String,
        mut controller: AgentController,
    ) -> Result<SessionTabId, SkillSessionTabIdExhausted> {
        if !self.session_tabs.can_allocate() {
            let shutdown_failed = controller.shutdown().is_err();
            if shutdown_failed || controller.has_pending_cleanup() {
                self.pending_launches
                    .retain_failed(RetainedFailedController {
                        target: pending::PendingLaunchTarget::Skill(key),
                        controller,
                        manual_cleanup: None,
                    });
            }
            return Err(SkillSessionTabIdExhausted);
        }
        let readiness = controller.active_lifecycle_dir().map(|lifecycle_dir| {
            crate::agent::ReadinessTracker::new(
                std::time::Instant::now(),
                controller.frontend_kind(),
                lifecycle_dir.to_path_buf(),
            )
        });
        let id = self
            .session_tabs
            .add_skill_session(key, title, token, controller)?;
        if let Some(tracker) = readiness {
            self.pending_launches
                .track_readiness(pending::PendingLaunchTarget::Skill(key), tracker);
        }
        Ok(id)
    }

    pub(crate) fn remove_skill_session(&mut self, id: SessionTabId) -> Option<RemovedSkillSession> {
        let removed = self.session_tabs.remove_skill_session(id);
        if let Some(ref session) = removed {
            self.pending_launches
                .cancel_target(&pending::PendingLaunchTarget::Skill(session.key));
        }
        removed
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
            BrainTab::Session(id) => self.session_tabs.title(id),
            BrainTab::Main => None,
        }
    }

    #[must_use]
    pub(crate) fn tab_titles(&self) -> Vec<String> {
        let mut titles = vec!["Brain".to_owned()];
        titles.extend(self.session_tabs.titles().map(str::to_owned));
        titles
    }

    pub(crate) fn shutdown_controllers(&mut self) -> Vec<AgentError> {
        let mut errors = Vec::new();
        if let Some(controller) = &mut self.main {
            if let Err(error) = controller.shutdown() {
                errors.push(error);
            }
        }
        errors.extend(self.session_tabs.shutdown_controllers());
        errors
    }

    #[cfg(test)]
    pub(super) const fn set_next_session_tab_id(&mut self, next_id: u32) {
        self.session_tabs.set_next_id(next_id);
    }

    #[cfg(test)]
    pub(super) const fn next_session_tab_id(&self) -> u32 {
        self.session_tabs.next_id()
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
