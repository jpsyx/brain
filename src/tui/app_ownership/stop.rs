//! Stopping a launch that may not have its conversation, and going back.

use crate::tui::App;
use crate::tui::app_manual_session::{MainRetireReason, MainRetirement, ManualLaunchTarget};
use crate::tui::model::BrainTab;
use crate::tui::state::{AdditionalRetireKind, AdmissionKind, AdmissionPhase, StoppedNote};

impl App {
    pub(super) fn stop_refused_launch(&mut self, checked: &super::refusal::CheckedStop) {
        let Some(record) = self
            .brain
            .admissions()
            .find_by_tab(checked.handle.tab)
            .cloned()
        else {
            return;
        };
        if record.handle != checked.handle
            || record.phase != AdmissionPhase::Live
            || !checked.launch.still_refused(&checked.report)
            || !self
                .brain
                .watched_launches()
                .iter()
                .any(|(tab, launch)| *tab == record.handle.tab && *launch == checked.launch)
        {
            return;
        }
        crate::logging::log(format!(
            "ownership stopped launch={} kind={:?}",
            checked.launch.nonce.get(..8).unwrap_or("?"),
            std::mem::discriminant(&checked.reason)
        ));
        let reopens = matches!(record.kind, AdmissionKind::Main | AdmissionKind::Manual(_));
        if !matches!(record.kind, AdmissionKind::Receiver(_)) {
            self.brain.admissions_mut().set_note(
                record.handle,
                StoppedNote {
                    text: checked.reason.text(reopens),
                    reopens,
                },
            );
        }
        let target = match &record.kind {
            AdmissionKind::Main => {
                self.brain.discard_main_requests();
                Some(crate::tui::state::PendingLaunchTarget::Main)
            }
            AdmissionKind::Manual(id) => Some(crate::tui::state::PendingLaunchTarget::Additional(
                id.as_str().to_owned(),
            )),
            AdmissionKind::Skill(key) => Some(crate::tui::state::PendingLaunchTarget::Skill(*key)),
            AdmissionKind::Receiver(_) => None,
        };
        if let Some(target) = target {
            self.brain.cancel_pending_target(&target);
        }
        if self.brain.begin_refused_stop(record) {
            self.services.ownership_work().accept_refused_stop(checked);
        }
        self.sync_panel_geometry();
    }

    pub(super) fn finish_refused_stops(&mut self) {
        for (record, ownership_nonce) in self.brain.poll_refused_stops() {
            if self.brain.admissions().handle_for_tab(record.handle.tab) != Some(record.handle) {
                continue;
            }
            match (record.kind, record.handle.tab) {
                (AdmissionKind::Main, _) => {
                    let _ = self.brain.take_main_controller_only();
                    self.brain.disarm_resume_arrival();
                    let handles = self.brain.projected_handles();
                    self.finalize_main_retirement(
                        MainRetirement {
                            reason: MainRetireReason::Refused,
                            ownership_nonce,
                        },
                        &handles,
                    );
                }
                (AdmissionKind::Manual(id), BrainTab::Session(tab)) => {
                    let kind = self
                        .brain
                        .take_deferred_additional_retire(id.as_str())
                        .map_or(AdditionalRetireKind::KeepTab, |deferred| deferred.kind);
                    if let Err(error) = self.finalize_additional_retirement(tab, &id, kind) {
                        self.report_manual_launch_error(&error);
                    }
                }
                (AdmissionKind::Skill(_), _) => self.finish_refused_skill_session(record.handle),
                (AdmissionKind::Receiver(_), _) => {
                    let _ = self.brain.admissions_mut().mark_live(record.handle);
                }
                (AdmissionKind::Manual(_), BrainTab::Main) => {}
            }
        }
    }

    /// Go back to the saved conversation of a stopped tab. `false` when `tab` is
    /// not stopped, or has none.
    pub(in crate::tui) fn reopen_stopped_tab(&mut self, tab: BrainTab) -> bool {
        let Some(entry) = self.brain.admissions().find_by_tab(tab) else {
            return false;
        };
        let reopens = entry.note.as_ref().is_some_and(|note| note.reopens);
        if entry.phase != AdmissionPhase::Stopped || !reopens {
            return false;
        }
        match (entry.kind.clone(), tab) {
            (AdmissionKind::Manual(manual_id), BrainTab::Session(id)) => {
                if let Err(error) = self.reopen_stopped_manual(id, &manual_id) {
                    self.fail_stopped_reopen(&crate::tui::state::PendingLaunchTarget::Additional(
                        manual_id.as_str().to_owned(),
                    ));
                    self.report_manual_launch_error(&error);
                }
            }
            _ => {
                self.open_or_focus_brain(None);
            }
        }
        true
    }

    pub(in crate::tui) fn fail_stopped_reopen(
        &mut self,
        target: &crate::tui::state::PendingLaunchTarget,
    ) {
        use crate::tui::state::FailedSessionTarget;
        let (kind, failed, fallback) = match target {
            crate::tui::state::PendingLaunchTarget::Main => {
                (AdmissionKind::Main, FailedSessionTarget::Main, "Main")
            }
            crate::tui::state::PendingLaunchTarget::Additional(id) => {
                let Some(id) = crate::manual_session::ManualSessionId::parse(id) else {
                    return;
                };
                (
                    AdmissionKind::Manual(id.clone()),
                    FailedSessionTarget::Additional(id),
                    "Session",
                )
            }
            crate::tui::state::PendingLaunchTarget::Skill(_) => return,
        };
        let title = self
            .brain
            .admissions()
            .find_by_kind(&kind)
            .map_or_else(|| fallback.to_owned(), |entry| entry.title.clone());
        self.brain
            .failed_sessions_mut()
            .record(failed, title, "Session could not start");
        self.rollback_failed_launch_admission(target);
    }

    /// The palette has no tab in hand: the selected one, or else the first.
    pub(in crate::tui) fn reopen_any_stopped_tab(&mut self) -> bool {
        let tabs = self
            .brain
            .projected_handles()
            .into_iter()
            .map(|handle| handle.tab);
        self.effective_brain_tab()
            .into_iter()
            .chain(tabs)
            .any(|tab| self.reopen_stopped_tab(tab))
    }

    fn reopen_stopped_manual(
        &mut self,
        id: crate::tui::model::SessionTabId,
        manual_id: &crate::manual_session::ManualSessionId,
    ) -> anyhow::Result<()> {
        let scope = self.manual_session_scope();
        let record = self
            .services
            .manual_sessions(&scope)?
            .into_iter()
            .find(|record| record.id == *manual_id)
            .ok_or_else(|| anyhow::anyhow!("manual session mapping was not found"))?;
        // The new launch takes the conversation again, like any saved tab.
        self.services.release_manual_session(manual_id, &scope)?;
        self.select_brain_tab(BrainTab::Session(id));
        self.brain
            .admissions_mut()
            .mark_starting(BrainTab::Session(id));
        self.launch_manual_session(
            ManualLaunchTarget::Additional {
                record,
                tab_id: Some(id),
            },
            None,
        )
    }
}
