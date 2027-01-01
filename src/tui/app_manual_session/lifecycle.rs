use anyhow::Context as _;

use crate::agent::SessionStore;
use crate::manual_session::ManualSessionRecord;
use crate::tui::App;
use crate::tui::app_brain::launch::arrival::ExitedPanel;
use crate::tui::model::{BrainTab, SessionTabId};
use crate::tui::state::{
    AdditionalRetireKind, DeferredAdditionalRetire, ManualSessionObservation, PendingLaunchTarget,
    RetainedFailedController,
};

use super::ManualLaunchTarget;

impl App {
    pub(crate) fn rename_manual_session(
        &mut self,
        tab_id: SessionTabId,
        name: &crate::manual_session::ManualSessionName,
    ) -> anyhow::Result<()> {
        let id = self
            .brain
            .manual_session_id(tab_id)
            .cloned()
            .context("manual session was not found")?;
        let record = self
            .services
            .rename_manual_session(&id, name, &self.manual_session_scope())
            .map_err(|error| {
                crate::logging::log(format!(
                    "manual session rename persist failed error={error:#}"
                ));
                error
            })?;
        // A pending preparation owns an exact claim snapshot for cancellation.
        // Publish title changes only once this tab has a spawned launch bundle.
        let spawned = self
            .brain
            .active_controller_mut(BrainTab::Session(tab_id))
            .and_then(|controller| controller.watched_launch());
        if let Some(launch) = spawned {
            self.sync_manual_session_title(&launch.nonce, &record);
        }
        self.brain
            .rename_manual_session(tab_id, &record)
            .map_err(|error| {
                crate::logging::log(format!(
                    "manual session rename tab update failed error={error:#}"
                ));
                error
            })
    }

    pub(super) fn sync_manual_session_title(&self, nonce: &str, record: &ManualSessionRecord) {
        if let Some(ownership) = self.context.ownership() {
            ownership.defer_title(nonce, record.name.as_str());
        }
    }

    pub(crate) fn close_manual_session(&mut self, id: SessionTabId) {
        self.retire_manual_session(id, AdditionalRetireKind::Close);
    }

    pub(in crate::tui) fn retire_manual_session(
        &mut self,
        id: SessionTabId,
        kind: AdditionalRetireKind,
    ) {
        let Some(manual_id) = self.brain.manual_session_id(id).cloned() else {
            return;
        };
        let target = PendingLaunchTarget::Additional(manual_id.as_str().to_owned());
        if let Some(handle) = self
            .brain
            .admissions()
            .handle_for_tab(BrainTab::Session(id))
            && self.brain.closing_manual_spawn(&target, handle)
        {
            return;
        }
        self.brain.cancel_pending_target(&target);

        if self.brain.has_retained_failed(&target) {
            self.brain
                .set_deferred_additional_retire(DeferredAdditionalRetire {
                    tab_id: id,
                    manual_id,
                    kind,
                });
            return;
        }
        if let Some(deferred) = self
            .brain
            .take_deferred_additional_retire(manual_id.as_str())
        {
            if let Err(error) =
                self.finalize_additional_retirement(deferred.tab_id, &deferred.manual_id, kind)
            {
                self.status
                    .set_error(format!("session could not close: {error}"));
            }
            return;
        }

        if let Some(handle) = self
            .brain
            .admissions()
            .handle_for_tab(BrainTab::Session(id))
        {
            let _ = self.brain.admissions_mut().mark_closing(handle);
        }
        if let Some(controller) = self.brain.active_controller_mut(BrainTab::Session(id)) {
            let shutdown_err = controller.shutdown_interactive().err();
            if shutdown_err.is_some() || controller.has_pending_cleanup() {
                let detail = shutdown_err.map(|error| error.to_string());
                if let Some(failed_controller) = self.brain.take_manual_controller_only(id) {
                    self.brain
                        .set_deferred_additional_retire(DeferredAdditionalRetire {
                            tab_id: id,
                            manual_id,
                            kind,
                        });
                    self.brain
                        .retain_failed_controller(RetainedFailedController {
                            target,
                            controller: failed_controller,
                            manual_cleanup: None,
                            skill_cleanup: None,
                        });
                }
                if let Some(detail) = detail {
                    self.status
                        .set_error(format!("session could not close: {detail}"));
                }
                return;
            }
        }
        let _ = self.brain.take_manual_controller_only(id);

        if let Err(error) = self.finalize_additional_retirement(id, &manual_id, kind) {
            self.status
                .set_error(format!("session could not close: {error}"));
        }
    }

    pub(in crate::tui) fn finalize_additional_retirement(
        &mut self,
        tab_id: SessionTabId,
        manual_id: &crate::manual_session::ManualSessionId,
        kind: AdditionalRetireKind,
    ) -> anyhow::Result<()> {
        if kind == AdditionalRetireKind::KeepTab {
            let _ = self.brain.take_manual_controller_only(tab_id);
            if let Some(handle) = self
                .brain
                .admissions()
                .handle_for_tab(BrainTab::Session(tab_id))
            {
                self.brain.admissions_mut().mark_stopped(handle);
            }
            return Ok(());
        }
        let scope = self.manual_session_scope();
        let db_result = match kind {
            AdditionalRetireKind::KeepTab => unreachable!(),
            AdditionalRetireKind::Close => self.services.close_manual_session(manual_id, &scope),
            AdditionalRetireKind::Release => {
                self.services.release_manual_session(manual_id, &scope)
            }
        };
        if let Err(error) = db_result {
            crate::logging::log(format!(
                "additional manual session {kind:?} failed (keeping Closing for retry): {error:#}"
            ));
            self.brain
                .set_deferred_additional_retire(DeferredAdditionalRetire {
                    tab_id,
                    manual_id: manual_id.clone(),
                    kind,
                });
            return Err(error);
        }
        let old_handles = self.brain.projected_handles();
        self.brain.finish_closing_manual_session(tab_id, manual_id);
        self.reconcile_brain_after_change(&old_handles);
        self.reload_after_brain();
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn close_active_user_session(&mut self) {
        let Some(BrainTab::Session(id)) = self.effective_brain_tab() else {
            return;
        };
        self.close_user_session(id);
    }

    #[cfg(test)]
    pub(crate) fn close_user_session(&mut self, id: SessionTabId) {
        if self.brain.is_receiver_session_tab(BrainTab::Session(id)) {
            return;
        }
        if self.brain.is_manual_session_tab(BrainTab::Session(id)) {
            self.close_manual_session(id);
        } else if self.brain.is_skill_session_tab(BrainTab::Session(id)) {
            self.close_skill_session(id);
        }
    }

    pub(crate) fn tick_manual_sessions(&mut self) {
        self.close_exited_brain_panel();
        let _ = self.drain_main_requests();
        for observation in self.brain.manual_session_observations() {
            self.retire_exited_manual_session(&observation);
        }
    }

    /// Retire one Additional panel whose agent has exited. `false` if its exit
    /// decision is not due.
    fn retire_exited_manual_session(&mut self, observation: &ManualSessionObservation) -> bool {
        let Some(outcome) = self
            .brain
            .manual_exit_decision(observation, self.services.monotonic_now())
        else {
            return false;
        };
        crate::logging::log(format!(
            "manual session tab exited outcome={}",
            match &outcome {
                ExitedPanel::Close => "close",
                ExitedPanel::StartupFailed => "startup_failed",
                ExitedPanel::RetryFresh { .. } => "retry_fresh",
            }
        ));
        match outcome {
            ExitedPanel::Close => self.close_manual_session(observation.id),
            ExitedPanel::StartupFailed => {
                if let Err(error) = self
                    .retain_failed_manual_startup(observation.id, &observation.manual_session_id)
                {
                    self.report_manual_launch_error(&error);
                } else {
                    self.status.set_error(self.startup_exit_notice());
                }
            }
            ExitedPanel::RetryFresh { refused } => {
                self.brain.refuse_resume_id(refused);
                if let Err(error) =
                    self.retry_manual_session(observation.id, &observation.manual_session_id)
                {
                    self.brain.record_manual_restore_failed(observation.id);
                    self.report_manual_launch_error(&error);
                }
            }
        }
        true
    }

    /// [`Self::retire_exited_manual_session`] for the session readiness names.
    pub(in crate::tui) fn retire_exited_additional(&mut self, manual_id: &str) -> bool {
        self.brain
            .manual_session_observations()
            .into_iter()
            .find(|observation| observation.manual_session_id.as_str() == manual_id)
            .is_some_and(|observation| self.retire_exited_manual_session(&observation))
    }

    fn retain_failed_manual_startup(
        &mut self,
        tab_id: SessionTabId,
        manual_id: &crate::manual_session::ManualSessionId,
    ) -> anyhow::Result<()> {
        // This exit is reported here, so readiness must not report it again.
        self.brain
            .cancel_pending_target(&PendingLaunchTarget::Additional(
                manual_id.as_str().to_owned(),
            ));
        if let Some(controller) = self.brain.active_controller_mut(BrainTab::Session(tab_id)) {
            let stopped = controller.shutdown_interactive();
            if stopped.is_err() || controller.has_pending_cleanup() {
                if let Some(handle) = self
                    .brain
                    .admissions()
                    .handle_for_tab(BrainTab::Session(tab_id))
                {
                    let _ = self.brain.admissions_mut().mark_closing(handle);
                }
                if let Some(failed_controller) = self.brain.take_manual_controller_only(tab_id) {
                    self.brain
                        .set_deferred_additional_retire(DeferredAdditionalRetire {
                            tab_id,
                            manual_id: manual_id.clone(),
                            kind: AdditionalRetireKind::Release,
                        });
                    self.brain
                        .retain_failed_controller(RetainedFailedController {
                            target: PendingLaunchTarget::Additional(manual_id.as_str().to_owned()),
                            controller: failed_controller,
                            manual_cleanup: None,
                            skill_cleanup: None,
                        });
                }
                // A cleanup that only has to wait still leaves a plain startup exit.
                return stopped.map(|_| ()).map_err(Into::into);
            }
        }
        if let Err(error) = self
            .services
            .release_manual_session(manual_id, &self.manual_session_scope())
        {
            if let Some(handle) = self
                .brain
                .admissions()
                .handle_for_tab(BrainTab::Session(tab_id))
            {
                let _ = self.brain.admissions_mut().mark_closing(handle);
            }
            let _ = self.brain.take_manual_controller_only(tab_id);
            self.brain
                .set_deferred_additional_retire(DeferredAdditionalRetire {
                    tab_id,
                    manual_id: manual_id.clone(),
                    kind: AdditionalRetireKind::Release,
                });
            return Err(error);
        }
        Ok(())
    }

    fn retry_manual_session(
        &mut self,
        tab_id: SessionTabId,
        manual_id: &crate::manual_session::ManualSessionId,
    ) -> anyhow::Result<()> {
        if let Some(controller) = self.brain.active_controller_mut(BrainTab::Session(tab_id)) {
            controller.shutdown()?;
        }
        let record = self
            .services
            .manual_sessions(&self.manual_session_scope())?
            .into_iter()
            .find(|record| record.id == *manual_id)
            .ok_or_else(|| anyhow::anyhow!("manual session mapping was not found"))?;
        self.launch_manual_session(
            ManualLaunchTarget::Additional {
                record,
                tab_id: Some(tab_id),
            },
            None,
        )?;
        Ok(())
    }

    pub(in crate::tui) fn mark_manual_session_turn_started(&mut self, tab_id: SessionTabId) {
        let Some(id) = self.brain.manual_session_id(tab_id).cloned() else {
            return;
        };
        let now = self.services.monotonic_now();
        self.brain.arm_manual_readiness_timeout(&id, now);
        if let Err(error) =
            SessionStore::mark_active(&self.services, id.as_str(), &self.manual_session_scope())
        {
            crate::logging::log(format!("marking manual session active failed: {error:#}"));
        }
    }
}
