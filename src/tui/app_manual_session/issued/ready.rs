//! One completed worker stays under a rollback guard until the UI accepts it.

use super::{ManualHandoff, ManualLaunchTarget, ManualSpawn};
use crate::agent::AgentController;
use crate::tui::App;
use crate::tui::app_manual_session::MainHistoryState;
use crate::tui::model::BrainTab;
use crate::tui::state::{
    DeferredManualCleanup, ManualCleanupKind, PendingLaunchTarget, RetainedFailedController,
};
use anyhow::Result;

impl ManualSpawn {
    pub(in crate::tui) fn join(self, app: &mut App) -> ReadyManualSpawn<'_> {
        let (controller, result) = self.spawn.finish();
        ReadyManualSpawn {
            app,
            target: self.target,
            generation: self.generation,
            result: result.err(),
            pending: Some((controller, self.handoff)),
        }
    }
}

impl App {
    fn adopt_manual_spawn(
        &mut self,
        handoff: ManualHandoff,
        controller: AgentController,
    ) -> Result<BrainTab> {
        let ManualHandoff {
            target,
            cleanup,
            response_id,
            resumed_session_id,
            prompt_started_turn,
            select_on_ready,
        } = handoff;
        let DeferredManualCleanup { record, scope, .. } = cleanup;
        match target {
            ManualLaunchTarget::Main => {
                crate::logging::log(format!(
                    "manual session launch ok target=main resumed={}",
                    resumed_session_id.is_some()
                ));
                self.brain.set_main_history(MainHistoryState::FirstAdoption);
                Ok(self.attach_main_controller(
                    controller,
                    response_id,
                    record.agent_session.as_str().to_owned(),
                    resumed_session_id,
                    prompt_started_turn,
                    select_on_ready,
                ))
            }
            ManualLaunchTarget::Additional { tab_id, .. } => {
                let manual_id = record.id.clone();
                match self.attach_additional_manual_controller(
                    tab_id,
                    record,
                    controller,
                    resumed_session_id,
                    select_on_ready,
                ) {
                    Ok(tab) => {
                        crate::logging::log("manual session launch ok target=additional");
                        Ok(tab)
                    }
                    Err(error) => {
                        crate::logging::log(format!(
                            "manual session tab attach failed error={error:#}"
                        ));
                        let pending_target = crate::tui::state::PendingLaunchTarget::Additional(
                            manual_id.as_str().to_owned(),
                        );
                        if !self.brain.has_retained_failed(&pending_target) {
                            self.services.release_manual_session(&manual_id, &scope)?;
                        }
                        Err(error)
                    }
                }
            }
        }
    }
}

// No batch of controllers leaves the table. Until the exact admission accepts
// this one, an interrupted handoff returns it to the normal stop/rollback path.
pub(in crate::tui) struct ReadyManualSpawn<'a> {
    app: &'a mut App,
    target: PendingLaunchTarget,
    generation: u64,
    result: Option<crate::agent::AgentError>,
    pending: Option<(AgentController, ManualHandoff)>,
}

impl ReadyManualSpawn<'_> {
    pub(super) fn settle(mut self) {
        let (controller, handoff) = self.pending.as_ref().expect("one pending handoff");
        if !self
            .app
            .brain
            .is_pending_generation_authorized(&self.target, self.generation)
            || !self.app.manual_destination_matches(
                &self.target,
                self.generation,
                handoff.cleanup.handle,
                &handoff.target,
            )
        {
            return;
        }
        let saved = handoff.cleanup.kind == ManualCleanupKind::SavedClaimedOrReplaced;
        if let Some(error) = self.result.take() {
            self.app
                .manual_launch_failed(&self.target, saved, &error.into());
            return;
        }
        if matches!(handoff.target, ManualLaunchTarget::Additional { .. })
            && let Some(launch) = controller.watched_launch()
        {
            self.app
                .sync_manual_session_title(&launch.nonce, &handoff.cleanup.record);
        }
        let (controller, handoff) = self.pending.take().expect("authorized handoff");
        match self.app.adopt_manual_spawn(handoff, controller) {
            Ok(_) => self.app.clear_failed_pending_launch(&self.target),
            Err(error) => self.app.manual_launch_failed(&self.target, saved, &error),
        }
    }
}

impl Drop for ReadyManualSpawn<'_> {
    fn drop(&mut self) {
        let Some((mut controller, mut handoff)) = self.pending.take() else {
            return;
        };
        let handle = handoff.cleanup.handle;
        // A successful reopen took over the existing reservation's machine
        // claim. Closing it before adoption must keep the replacement nonce.
        if let ManualCleanupKind::ReservedReuse {
            original,
            stopped_nonce,
        } = &mut handoff.cleanup.kind
            && self.result.is_none()
            && self.app.brain.admissions().handle_for_tab(handle.tab) == Some(handle)
            && matches!(self.app.brain.main_history(), MainHistoryState::Reserved(current) if current == original.as_ref())
        {
            *stopped_nonce = controller.watched_launch().map(|launch| launch.nonce);
        } else {
            controller.reject_unadopted_spawn();
        }
        self.app
            .brain
            .retain_failed_controller(RetainedFailedController {
                target: self.target.clone(),
                controller,
                manual_cleanup: Some(handoff.cleanup),
                skill_cleanup: None,
            });
        if self
            .app
            .brain
            .is_pending_generation_authorized(&self.target, self.generation)
            && self.app.manual_destination_matches(
                &self.target,
                self.generation,
                handle,
                &handoff.target,
            )
        {
            self.app.brain.closing_manual_spawn(&self.target, handle);
        }
    }
}
