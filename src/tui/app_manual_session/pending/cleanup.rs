//! Undo a rejected manual spawn only after its original controller stopped.

use crate::tui::App;
use crate::tui::app_manual_session::MainHistoryState;
use crate::tui::state::{
    AdmissionPhase, ManualCleanupKind, PendingLaunchTarget, RetainedFailedController,
};

impl App {
    pub(super) fn finish_manual_cleanup(
        &mut self,
        item: RetainedFailedController,
        errors: &mut Vec<crate::agent::AgentError>,
    ) {
        if let Some(ref cleanup) = item.manual_cleanup {
            if self.brain.superseded_manual_cleanup(&item.target, cleanup) {
                return;
            }
            let result = match (&cleanup.kind, cleanup.binding.session()) {
                (
                    ManualCleanupKind::ReservedReuse {
                        original,
                        stopped_nonce,
                    },
                    bound,
                ) => self.reconcile_reopened_main(
                    original,
                    stopped_nonce.as_deref(),
                    bound,
                    cleanup.handle,
                ),
                (_, Some(bound)) => self.services.release_manual_session_checked(
                    &cleanup.record.id,
                    bound,
                    cleanup.pid,
                    &cleanup.scope,
                ),
                (ManualCleanupKind::SavedClaimedOrReplaced, None) => {
                    self.services.release_manual_session_checked(
                        &cleanup.record.id,
                        &cleanup.record.agent_session,
                        cleanup.pid,
                        &cleanup.scope,
                    )
                }
                (ManualCleanupKind::AttachedResumed, None) => self
                    .services
                    .detach_attached_manual_session(&cleanup.record, cleanup.pid, &cleanup.scope),
                (ManualCleanupKind::FreshMain, None) => self.services.rollback_fresh_main_session(
                    &cleanup.record,
                    cleanup.pid,
                    &cleanup.scope,
                ),
                (ManualCleanupKind::FreshAdditional, None) => self
                    .services
                    .rollback_fresh_manual_session(&cleanup.record, cleanup.pid, &cleanup.scope),
            };
            let cleaned = result.is_ok();
            if let Err(error) = result {
                let terminal = error
                    .downcast_ref::<crate::state::ManualSessionStoreError>()
                    .is_some_and(|e| {
                        matches!(
                            e,
                            crate::state::ManualSessionStoreError::MappingNotFound
                                | crate::state::ManualSessionStoreError::NativeSessionNotClaimed
                        )
                    });
                if terminal {
                    crate::logging::log(format!(
                        "deferred manual session cleanup already settled or ownership changed: {error:#}"
                    ));
                } else {
                    crate::logging::log(format!(
                        "deferred manual session cleanup failed after shutdown (retaining for retry): {error:#}"
                    ));
                    errors.push(crate::agent::AgentError::Frontend(format!(
                        "deferred manual session cleanup failed: {error:#}"
                    )));
                    self.brain.retain_failed_controller(item);
                    return;
                }
            }
            let handle = cleanup.handle;
            if self
                .brain
                .admissions()
                .find_by_tab(handle.tab)
                .is_some_and(|entry| {
                    entry.handle == handle && entry.phase == AdmissionPhase::Closing
                })
            {
                let previous = self.brain.projected_handles();
                if item.target == PendingLaunchTarget::Main {
                    self.brain.clear_session();
                    self.brain.disarm_resume_arrival();
                    if cleaned
                        && cleanup.kind == ManualCleanupKind::FreshMain
                        && cleanup.binding.session().is_none()
                        && matches!(self.brain.main_history(), MainHistoryState::FirstAdoption)
                    {
                        self.brain.set_main_history(MainHistoryState::ClosedUnbound);
                    }
                }
                let _ = self.brain.take_deferred_focus(&item.target);
                self.brain.admissions_mut().remove(handle);
                self.reconcile_brain_after_change(&previous);
            }
        }
    }
}
