//! Attaching spawned manual and skill controllers onto their already-admitted
//! `SessionHandle`s while respecting user navigation that occurred in flight.

use anyhow::Result;

use crate::agent::AgentController;
use crate::manual_session::ManualSessionRecord;
use crate::skill_session::SkillSessionKey;
use crate::tui::App;
use crate::tui::model::{BrainTab, SessionHandle, SessionTabId};
use crate::tui::state::{AdmissionKind, PendingLaunchTarget};

impl App {
    /// Attach a live Main controller to its admitted Main tab without stealing
    /// focus if the user navigated elsewhere while the launch was in flight.
    pub(in crate::tui) fn attach_main_controller(
        &mut self,
        controller: AgentController,
        response_id: String,
        agent_session_id: String,
        resumed_session_id: Option<String>,
        prompt_started_turn: bool,
        select_on_ready: bool,
    ) -> BrainTab {
        let deferred = self.brain.take_deferred_focus(&PendingLaunchTarget::Main);
        let old_handles = self.brain.projected_handles();
        let now = self.services.monotonic_now();
        self.brain
            .record_interactive_session_started(response_id, agent_session_id);
        self.brain
            .install_main_with_readiness(controller, now, prompt_started_turn);
        self.brain.arm_main_startup(resumed_session_id, now);
        if prompt_started_turn {
            self.mark_brain_turn_started();
        }
        let new_handles = self.brain.projected_handles();
        if select_on_ready {
            let unsuperseded = deferred.is_none_or(|saved| {
                saved.nav_revision == self.shell.navigation_revision() && self.overlay.is_none()
            });
            if unsuperseded
                && let Some(handle) = self.brain.admissions().handle_for_tab(BrainTab::Main)
            {
                self.shell.focus_explicit_launch(handle, &new_handles);
            } else {
                self.shell.reconcile_brain_tabs(&old_handles, &new_handles);
            }
        } else {
            self.shell.reconcile_brain_tabs(&old_handles, &new_handles);
        }
        self.sync_panel_geometry();
        let _ = self.drain_main_requests();
        BrainTab::Main
    }

    /// Attach a live Additional manual controller to its already-admitted
    /// `SessionTabId` (or replace an existing tab's controller on relaunch).
    pub(in crate::tui) fn attach_additional_manual_controller(
        &mut self,
        tab_id: Option<SessionTabId>,
        record: ManualSessionRecord,
        controller: AgentController,
        resumed_session_id: Option<String>,
        select_on_ready: bool,
    ) -> Result<BrainTab> {
        let pending_target = PendingLaunchTarget::Additional(record.id.as_str().to_owned());
        let deferred = self.brain.take_deferred_focus(&pending_target);
        let old_handles = self.brain.projected_handles();
        let now = self.services.monotonic_now();
        let attached_id = if let Some(id) = tab_id.filter(|id| {
            self.brain
                .active_controller(BrainTab::Session(*id))
                .is_some()
        }) {
            self.brain
                .replace_manual_controller_at(id, &record, controller, resumed_session_id, now)
                .map(|()| id)?
        } else if let Some(handle) = self
            .brain
            .admissions()
            .find_by_kind(&AdmissionKind::Manual(record.id.clone()))
            .map(|entry| entry.handle)
        {
            let BrainTab::Session(id) = handle.tab else {
                anyhow::bail!("manual session admission missing SessionTabId");
            };
            self.brain.attach_manual_session_at(
                id,
                handle,
                record,
                controller,
                resumed_session_id,
                now,
            );
            id
        } else {
            self.brain
                .add_manual_session_at(record, controller, resumed_session_id, now)
                .map_err(anyhow::Error::from)?
        };
        self.brain.arm_manual_startup(attached_id, now);
        let tab = BrainTab::Session(attached_id);
        let new_handles = self.brain.projected_handles();
        if select_on_ready {
            let unsuperseded = deferred.is_none_or(|saved| {
                saved.nav_revision == self.shell.navigation_revision() && self.overlay.is_none()
            });
            if unsuperseded && let Some(handle) = self.brain.admissions().handle_for_tab(tab) {
                self.shell.focus_explicit_launch(handle, &new_handles);
            } else {
                self.shell.reconcile_brain_tabs(&old_handles, &new_handles);
            }
        } else {
            self.shell.reconcile_brain_tabs(&old_handles, &new_handles);
        }
        self.sync_panel_geometry();
        Ok(tab)
    }

    /// Attach a live Skill controller onto its already-admitted `SessionHandle`.
    pub(in crate::tui) fn attach_skill_controller(
        &mut self,
        key: SkillSessionKey,
        title: String,
        token: String,
        controller: AgentController,
        focus: bool,
    ) -> Result<SessionHandle> {
        let pending_target = PendingLaunchTarget::Skill(key);
        let deferred = self.brain.take_deferred_focus(&pending_target);
        let old_handles = self.brain.projected_handles();
        let now = self.services.monotonic_now();
        let handle = if let Some(existing) = self
            .brain
            .admissions()
            .find_by_kind(&AdmissionKind::Skill(key))
            .map(|entry| entry.handle)
        {
            let BrainTab::Session(_) = existing.tab else {
                anyhow::bail!("skill session admission missing SessionTabId");
            };
            self.brain
                .attach_skill_session_at(existing, key, title, token, controller, now);
            existing
        } else {
            let id = self
                .brain
                .add_skill_session_at(key, title, token, controller, now)
                .map_err(anyhow::Error::from)?;
            self.brain
                .admissions()
                .handle_for_tab(BrainTab::Session(id))
                .ok_or_else(|| anyhow::anyhow!("skill session handle missing after add"))?
        };
        let new_handles = self.brain.projected_handles();
        let unsuperseded = deferred.is_none_or(|saved| {
            saved.nav_revision == self.shell.navigation_revision() && self.overlay.is_none()
        });
        if focus && unsuperseded {
            self.shell.focus_explicit_launch(handle, &new_handles);
        } else {
            self.shell.reconcile_brain_tabs(&old_handles, &new_handles);
        }
        self.sync_panel_geometry();
        Ok(handle)
    }
}
