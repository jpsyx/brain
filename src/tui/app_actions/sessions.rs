//! Unified session-management command dispatch shared by direct shortcuts and
//! the command palette: Close any admitted session or waiting skill, Focus or
//! Reopen Main, and Retry failed sessions.

use crate::tui::App;
use crate::tui::app_brain::receiver::ReceiverCloseOutcome;
use crate::tui::modal_state::FlashKind;
use crate::tui::model::BrainTab;
use crate::tui::state::{
    AdmissionKind, AdmissionPhase, CloseTarget, FailedSessionTarget, PendingLaunchTarget,
};

impl App {
    /// Capture the active projected session handle and route through the
    /// single `close_session_target` dispatcher (used by direct `Ctrl+X`).
    pub(crate) fn close_active_session(&mut self) {
        let Some(tab) = self.effective_brain_tab() else {
            return;
        };
        let Some(handle) = self
            .brain
            .projected_handles()
            .into_iter()
            .find(|handle| handle.tab == tab)
        else {
            return;
        };
        self.close_session_target(CloseTarget::Tab(handle));
    }

    /// Revalidate a captured `CloseTarget` against live admissions/waiting
    /// state and close it. Never falls through to a newer occupant.
    pub(crate) fn close_session_target(&mut self, target: CloseTarget) {
        match target {
            CloseTarget::Waiting(waiting_id) => {
                if !self.brain.remove_pending_skill_by_id(waiting_id) {
                    self.status.set_flash(FlashKind::Info(
                        "That session has already closed.".to_owned(),
                    ));
                }
            }
            CloseTarget::Tab(handle) => {
                let Some(admission) = self
                    .brain
                    .projected_tabs()
                    .into_iter()
                    .find(|tab| tab.handle == handle)
                else {
                    self.status.set_flash(FlashKind::Info(
                        "That session has already closed.".to_owned(),
                    ));
                    return;
                };
                match admission.kind {
                    AdmissionKind::Main => {
                        self.brain
                            .failed_sessions_mut()
                            .clear_target(&FailedSessionTarget::Main);
                        self.close_main_session();
                    }
                    AdmissionKind::Manual(manual_id) => {
                        self.brain
                            .failed_sessions_mut()
                            .clear_target(&FailedSessionTarget::Additional(manual_id.clone()));
                        if let BrainTab::Session(id) = handle.tab {
                            if self.brain.active_controller(handle.tab).is_none()
                                && admission.phase == AdmissionPhase::Starting
                            {
                                let launch_target =
                                    PendingLaunchTarget::Additional(manual_id.as_str().to_owned());
                                if self.brain.closing_manual_spawn(&launch_target, handle) {
                                    return;
                                }
                                self.brain.cancel_pending_launch(&launch_target);
                                let old_handles = self.brain.projected_handles();
                                let _ = self.brain.admissions_mut().remove(handle);
                                self.reconcile_brain_after_change(&old_handles);
                            } else {
                                self.close_manual_session(id);
                            }
                        }
                    }
                    AdmissionKind::Skill(key) => {
                        self.brain
                            .failed_sessions_mut()
                            .clear_target(&FailedSessionTarget::Skill(key));
                        if let BrainTab::Session(id) = handle.tab {
                            self.close_skill_session(id);
                        }
                    }
                    AdmissionKind::Receiver(_) => match self.close_receiver_tab(handle) {
                        ReceiverCloseOutcome::Canceled => {}
                        ReceiverCloseOutcome::AnswerPreserved => {
                            self.status.set_flash(FlashKind::Info(
                                "Final answer already committed; preserving delivery.".to_owned(),
                            ));
                        }
                        ReceiverCloseOutcome::AlreadyClosed => {
                            self.status.set_flash(FlashKind::Info(
                                "That session has already closed.".to_owned(),
                            ));
                        }
                        ReceiverCloseOutcome::CleanupRetrying => {
                            self.status.set_flash(FlashKind::Info(
                                "Receiver session is finishing cleanup.".to_owned(),
                            ));
                        }
                        ReceiverCloseOutcome::DeferredError => {
                            self.status.set_error(
                                "Receiver session could not be canceled yet; try again.".to_owned(),
                            );
                        }
                    },
                }
            }
        }
    }

    /// Focus Main when already admitted, wait with feedback when Closing, or
    /// reopen Main through the standard ensure path when closed.
    pub(crate) fn focus_or_reopen_main_session(&mut self) {
        if self.brain.is_main_closing() {
            self.status.set_flash(FlashKind::Info(
                "Main is still closing. Retry when it finishes.".to_owned(),
            ));
            return;
        }
        if self.brain.main_admitted() {
            let _ = self.select_brain_tab(BrainTab::Main);
        } else {
            self.open_or_focus_brain(None);
        }
    }

    /// Prune stale retry entries and retry the selected failed session, or
    /// inform the user when none are currently retryable.
    pub(crate) fn retry_failed_session_command(&mut self) {
        if self.reopen_any_stopped_tab() {
            return;
        }
        let main_admitted = self.brain.main_admitted();
        let active_manual_ids: std::collections::HashSet<_> = self
            .brain
            .projected_tabs()
            .into_iter()
            .filter_map(|tab| match tab.kind {
                AdmissionKind::Manual(id) => Some(id),
                _ => None,
            })
            .collect();
        let active_skills: std::collections::HashSet<_> = self
            .brain
            .projected_tabs()
            .into_iter()
            .filter_map(|tab| match tab.kind {
                AdmissionKind::Skill(key) => Some(key),
                _ => None,
            })
            .collect();
        let saved_manual_ids: Option<std::collections::HashSet<_>> = self
            .services
            .manual_sessions(&self.manual_session_scope())
            .ok()
            .map(|records| records.into_iter().map(|record| record.id).collect());
        self.brain
            .failed_sessions_mut()
            .retain(|entry| match &entry.target {
                FailedSessionTarget::Main => !main_admitted,
                FailedSessionTarget::Additional(id) => {
                    !active_manual_ids.contains(id)
                        && saved_manual_ids
                            .as_ref()
                            .is_none_or(|saved| saved.contains(id))
                }
                FailedSessionTarget::Skill(key) => !active_skills.contains(key),
            });
        let entries = self.brain.failed_sessions().entries().to_vec();
        if entries.is_empty() {
            self.status
                .set_flash(FlashKind::Info("No failed sessions to retry.".to_owned()));
            return;
        }
        if entries.len() == 1 {
            let id = entries[0].id;
            self.retry_failed_session_by_id(id);
            return;
        }
        // Retry the most recent failed entry if multiple are recorded.
        if let Some(last) = entries.last() {
            let id = last.id;
            self.retry_failed_session_by_id(id);
        }
    }

    pub(crate) fn retry_failed_session_by_id(&mut self, retry_id: u64) {
        let Some(entry) = self.brain.failed_sessions_mut().take_by_id(retry_id) else {
            self.status.set_flash(FlashKind::Info(
                "That failed session is no longer retryable.".to_owned(),
            ));
            return;
        };
        match entry.target {
            FailedSessionTarget::Main => {
                if !self.brain.main_admitted() {
                    self.open_or_focus_brain(None);
                }
            }
            FailedSessionTarget::Additional(manual_id) => {
                if let Ok(records) = self.services.manual_sessions(&self.manual_session_scope())
                    && let Some(record) = records.into_iter().find(|r| r.id == manual_id)
                {
                    let _ = self.launch_manual_session(
                        crate::tui::app_manual_session::ManualLaunchTarget::Additional {
                            record,
                            tab_id: None,
                        },
                        None,
                    );
                } else {
                    self.status.set_flash(FlashKind::Info(
                        "That failed session is no longer retryable.".to_owned(),
                    ));
                }
            }
            FailedSessionTarget::Skill(key) => {
                self.run_skill_session(key);
            }
        }
    }
}
