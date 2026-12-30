//! Bulk preserve-and-close and fresh-scoped restore for the manual session set.
//!
//! Closing all manual sessions preserves every saved manual record in SQLite
//! (reserving Main and releasing stopped Additional locks without deleting rows)
//! and never touches Skill or Receiver sessions. Restoring reads fresh scoped
//! records from SQLite and launches Main followed by missing Additionals in
//! saved `position` order.

use crate::manual_session::ManualSessionRole;
use crate::tui::App;
use crate::tui::model::BrainTab;
use crate::tui::state::{
    AdditionalRetireKind, AdmissionKind, AdmissionPhase, DeferredAdditionalRetire,
    FailedSessionTarget, PendingLaunchTarget, RetainedFailedController,
};

use super::ManualLaunchTarget;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ManualSetIntent {
    Preserve,
    Restore,
}

impl App {
    /// Decide bulk manual-set intent from live admissions: while any manual
    /// session remains (including Starting or Closing), preserve-close; else
    /// restore from fresh scoped records.
    #[must_use]
    pub(crate) fn manual_set_intent(&self) -> ManualSetIntent {
        if self.brain.has_open_manual_sessions() {
            ManualSetIntent::Preserve
        } else {
            ManualSetIntent::Restore
        }
    }

    pub(crate) fn toggle_manual_sessions(&mut self) {
        match self.manual_set_intent() {
            ManualSetIntent::Preserve => self.preserve_all_manual_sessions(),
            ManualSetIntent::Restore => self.restore_all_manual_sessions(),
        }
    }

    /// Close all currently admitted manual sessions (Main + Additionals) while
    /// preserving their saved records in SQLite. Never touches Skill or
    /// Receiver sessions.
    pub(crate) fn preserve_all_manual_sessions(&mut self) {
        let targets: Vec<_> = self
            .brain
            .projected_tabs()
            .into_iter()
            .filter_map(|tab| match tab.kind {
                AdmissionKind::Main => Some((tab.handle, None)),
                AdmissionKind::Manual(id) => Some((tab.handle, Some(id))),
                AdmissionKind::Skill(_) | AdmissionKind::Receiver(_) => None,
            })
            .collect();

        let mut failures: Vec<String> = Vec::new();
        for (handle, additional_id) in targets {
            let Some(current) = self
                .brain
                .projected_tabs()
                .into_iter()
                .find(|tab| tab.handle == handle)
            else {
                continue;
            };
            match additional_id {
                None => {
                    self.close_main_session();
                }
                Some(manual_id) => {
                    if let BrainTab::Session(tab_id) = handle.tab {
                        let launch_target =
                            PendingLaunchTarget::Additional(manual_id.as_str().to_owned());
                        if self.brain.closing_manual_spawn(&launch_target, handle) {
                            continue;
                        }
                        if self.brain.active_controller(handle.tab).is_none()
                            && current.phase == AdmissionPhase::Starting
                        {
                            self.brain.cancel_pending_launch(&launch_target);
                            let old_handles = self.brain.projected_handles();
                            let _ = self.brain.admissions_mut().remove(handle);
                            self.reconcile_brain_after_change(&old_handles);
                            continue;
                        }
                        if self.brain.has_retained_failed(&launch_target) {
                            if !self
                                .brain
                                .has_deferred_additional_retire(manual_id.as_str())
                            {
                                self.brain.set_deferred_additional_retire(
                                    DeferredAdditionalRetire {
                                        tab_id,
                                        manual_id,
                                        kind: AdditionalRetireKind::Release,
                                    },
                                );
                            }
                            continue;
                        }
                        if let Some(deferred) = self
                            .brain
                            .take_deferred_additional_retire(manual_id.as_str())
                        {
                            if let Err(error) = self.finalize_additional_retirement(
                                deferred.tab_id,
                                &deferred.manual_id,
                                deferred.kind,
                            ) {
                                failures.push(format!("{}: {error}", current.title));
                            }
                            continue;
                        }
                        self.brain.cancel_pending_target(&launch_target);
                        let _ = self.brain.admissions_mut().mark_closing(handle);
                        if let Some(controller) = self.brain.active_controller_mut(handle.tab) {
                            let shutdown_err = controller.shutdown_interactive().err();
                            if shutdown_err.is_some() || controller.has_pending_cleanup() {
                                let detail = shutdown_err.map(|error| error.to_string());
                                if let Some(failed_controller) =
                                    self.brain.take_manual_controller_only(tab_id)
                                {
                                    self.brain.set_deferred_additional_retire(
                                        DeferredAdditionalRetire {
                                            tab_id,
                                            manual_id,
                                            kind: AdditionalRetireKind::Release,
                                        },
                                    );
                                    self.brain.retain_failed_controller(
                                        RetainedFailedController {
                                            target: launch_target,
                                            controller: failed_controller,
                                            manual_cleanup: None,
                                            skill_cleanup: None,
                                        },
                                    );
                                }
                                if let Some(detail) = detail {
                                    failures.push(format!("{}: {detail}", current.title));
                                }
                                continue;
                            }
                        }
                        let _ = self.brain.take_manual_controller_only(tab_id);
                        if let Err(error) = self.finalize_additional_retirement(
                            tab_id,
                            &manual_id,
                            AdditionalRetireKind::Release,
                        ) {
                            failures.push(format!("{}: {error}", current.title));
                        }
                    }
                }
            }
        }
        if !failures.is_empty() {
            self.status.set_error(format!(
                "Some manual sessions could not close: {}",
                failures.join("; ")
            ));
        }
        self.reload_after_brain();
    }

    /// Restore Main and every missing saved Additional in `position` order
    /// from a fresh scoped SQLite read, focusing Main when restored.
    pub(crate) fn restore_all_manual_sessions(&mut self) {
        let scope = self.manual_session_scope();
        let mut records = match self.services.manual_sessions(&scope) {
            Ok(records) => records,
            Err(error) => {
                self.report_manual_launch_error(&error);
                return;
            }
        };
        let mut main_restored = false;
        if !self.brain.main_admitted() {
            match self.launch_manual_session(ManualLaunchTarget::Main, None) {
                Ok(()) => main_restored = true,
                Err(error) => {
                    self.brain.failed_sessions_mut().record(
                        FailedSessionTarget::Main,
                        crate::manual_session::MAIN_SESSION_TITLE,
                        "Main could not start",
                    );
                    self.report_manual_launch_error(&error);
                }
            }
        }
        records.sort_by_key(|record| record.position);
        for record in records {
            if record.role == ManualSessionRole::Main
                || self
                    .brain
                    .manual_session_observations()
                    .iter()
                    .any(|tab| tab.manual_session_id == record.id)
            {
                continue;
            }
            let record_id = record.id.clone();
            let record_title = record.name.as_str().to_owned();
            if let Err(error) = self.launch_manual_session(
                ManualLaunchTarget::Additional {
                    record,
                    tab_id: None,
                },
                None,
            ) {
                self.brain.failed_sessions_mut().record(
                    FailedSessionTarget::Additional(record_id),
                    record_title,
                    "Session could not start",
                );
                self.report_manual_launch_error(&error);
            }
        }
        if main_restored || self.brain.main_admitted() {
            let _ = self.select_brain_tab(BrainTab::Main);
        }
    }
}
