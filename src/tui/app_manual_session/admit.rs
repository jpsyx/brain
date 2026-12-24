//! Ordered tab admission, deferred focus tracking, and single-transition
//! selection reconciliation for manual, skill, and receiver sessions.

use anyhow::Result;

use crate::skill_session::SkillSessionKey;
use crate::tui::App;
use crate::tui::model::{BrainTab, SessionHandle};
use crate::tui::state::{AdmissionKind, AdmissionPhase, DeferredFocus, PendingLaunchTarget};

use super::launch::ManualLaunchTarget;

impl App {
    /// Admit a manual launch before spawning its background preparation worker.
    ///
    /// Returns `(handle, launch_generation, newly_admitted)`. Explicit user
    /// requests (`select_on_ready == true`) select and focus the `Starting` tab
    /// immediately while saving prior focus/selection and `navigation_revision`
    /// so a failed launch can restore them if the user did not navigate away.
    /// Automatic restores (`select_on_ready == false`) preserve current focus
    /// and selection.
    pub(in crate::tui) fn admit_manual_launch(
        &mut self,
        target: &ManualLaunchTarget,
        select_on_ready: bool,
    ) -> Result<(SessionHandle, u64, bool)> {
        let old_handles = self.brain.projected_handles();
        let deferred = DeferredFocus {
            prev_selection: self.shell.active_brain_handle(&old_handles),
            prev_focus: self.shell.focus(),
            nav_revision: self.shell.navigation_revision(),
        };
        let (pending_target, handle, generation, newly_admitted) = match target {
            ManualLaunchTarget::Main => {
                if self
                    .brain
                    .admissions()
                    .find_by_kind(&AdmissionKind::Main)
                    .is_some()
                {
                    let handle = self
                        .brain
                        .admissions_mut()
                        .advance_main_generation()
                        .map_err(|_| anyhow::anyhow!("launch generation exhausted"))?;
                    (
                        PendingLaunchTarget::Main,
                        handle,
                        handle.generation,
                        false,
                    )
                } else {
                    let handle = self
                        .brain
                        .admissions_mut()
                        .admit_main("Brain")
                        .map_err(|_| anyhow::anyhow!("launch generation exhausted"))?;
                    (
                        PendingLaunchTarget::Main,
                        handle,
                        handle.generation,
                        true,
                    )
                }
            }
            ManualLaunchTarget::Additional {
                record,
                tab_id: Some(id),
            } => {
                let handle = self
                    .brain
                    .admissions()
                    .handle_for_tab(BrainTab::Session(*id))
                    .ok_or_else(|| anyhow::anyhow!("manual tab identity changed"))?;
                let generation = self
                    .brain
                    .admissions_mut()
                    .allocate_generation()
                    .map_err(|_| anyhow::anyhow!("launch generation exhausted"))?;
                (
                    PendingLaunchTarget::Additional(record.id.as_str().to_owned()),
                    handle,
                    generation,
                    false,
                )
            }
            ManualLaunchTarget::Additional {
                record,
                tab_id: None,
            } => {
                let kind = AdmissionKind::Manual(record.id.clone());
                let handle = self
                    .brain
                    .admissions_mut()
                    .admit_session(kind, record.name.as_str())
                    .map_err(|err| anyhow::anyhow!("manual session admission failed: {err:?}"))?;
                (
                    PendingLaunchTarget::Additional(record.id.as_str().to_owned()),
                    handle,
                    handle.generation,
                    true,
                )
            }
        };

        let new_handles = self.brain.projected_handles();
        if select_on_ready {
            self.brain.record_deferred_focus(pending_target, deferred);
            self.shell.focus_explicit_launch(handle, &new_handles);
        } else {
            self.shell.reconcile_brain_tabs(&old_handles, &new_handles);
        }
        self.sync_panel_geometry();
        Ok((handle, generation, newly_admitted))
    }

    /// Admit a skill session before spawning its background preparation worker.
    #[cfg(test)]
    pub(in crate::tui) fn admit_skill_launch(
        &mut self,
        key: SkillSessionKey,
        title: &str,
    ) -> Result<(SessionHandle, u64)> {
        self.admit_skill_launch_with_focus(key, title, true)
    }

    pub(in crate::tui) fn admit_skill_launch_with_focus(
        &mut self,
        key: SkillSessionKey,
        title: &str,
        focus: bool,
    ) -> Result<(SessionHandle, u64)> {
        let old_handles = self.brain.projected_handles();
        let deferred = DeferredFocus {
            prev_selection: self.shell.active_brain_handle(&old_handles),
            prev_focus: self.shell.focus(),
            nav_revision: self.shell.navigation_revision(),
        };
        let handle = self
            .brain
            .admissions_mut()
            .admit_session(AdmissionKind::Skill(key), title)
            .map_err(|err| anyhow::anyhow!("skill session admission failed: {err:?}"))?;
        let new_handles = self.brain.projected_handles();
        if focus {
            self.brain
                .record_deferred_focus(PendingLaunchTarget::Skill(key), deferred);
            self.shell.focus_explicit_launch(handle, &new_handles);
        } else {
            self.reconcile_brain_after_change(&old_handles);
        }
        self.sync_panel_geometry();
        Ok((handle, handle.generation))
    }

    /// Roll back a `Starting` admission when its pending launch fails or is
    /// rejected before attaching a live controller.
    pub(in crate::tui) fn rollback_failed_launch_admission(
        &mut self,
        target: &PendingLaunchTarget,
    ) {
        let deferred = self.brain.take_deferred_focus(target);
        let old_handles = self.brain.projected_handles();
        let kind = match target {
            PendingLaunchTarget::Main => AdmissionKind::Main,
            PendingLaunchTarget::Additional(id) => {
                let Some(manual_id) = crate::manual_session::ManualSessionId::parse(id) else {
                    return;
                };
                AdmissionKind::Manual(manual_id)
            }
            PendingLaunchTarget::Skill(key) => AdmissionKind::Skill(*key),
        };
        let starting_handle = self
            .brain
            .admissions()
            .find_by_kind(&kind)
            .filter(|entry| entry.phase == AdmissionPhase::Starting)
            .map(|entry| entry.handle);
        if let Some(handle) = starting_handle {
            self.brain.admissions_mut().remove(handle);
        }
        let new_handles = self.brain.projected_handles();
        if let Some(saved) = deferred {
            self.shell.restore_after_failed_launch(
                &old_handles,
                &new_handles,
                saved.prev_selection,
                saved.prev_focus,
                saved.nav_revision,
            );
        } else {
            self.shell.reconcile_brain_tabs(&old_handles, &new_handles);
        }
        self.sync_panel_geometry();
    }

    /// Run the single shell reconciliation transition after any tab insertion
    /// or removal (including background receiver attach/detach).
    pub(in crate::tui) fn reconcile_brain_after_change(&mut self, old_handles: &[SessionHandle]) {
        let new_handles = self.brain.projected_handles();
        self.shell.reconcile_brain_tabs(old_handles, &new_handles);
        let _ = self.sync_panel_rect();
    }
}
