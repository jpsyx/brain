//! Exact Skill admission and signal custody while a final spawn is in flight.

use super::super::BrainPanelState;
use crate::tui::app_skill_session::{ReadySkillSpawn, SkillCleanup, SkillSpawn};
use crate::tui::state::{AdmissionKind, AdmissionPhase, PendingLaunchTarget};

impl BrainPanelState {
    pub(in crate::tui) fn close_issued_skill_spawn(
        &mut self,
        handle: crate::tui::model::SessionHandle,
        key: crate::skill_session::SkillSessionKey,
    ) -> Option<String> {
        let target = PendingLaunchTarget::Skill(key);
        let token = self
            .pending_launches
            .issued_skills
            .iter()
            .find(|entry| entry.target == target && entry.handle() == handle)
            .map(|entry| entry.token().to_owned())
            .or_else(|| {
                self.pending_launches
                    .retained_failed
                    .iter()
                    .find_map(|entry| {
                        entry
                            .skill_cleanup
                            .as_ref()
                            .filter(|cleanup| cleanup.key == key && cleanup.handle == handle)
                            .map(|cleanup| cleanup.token.clone())
                    })
            })?;
        self.pending_launches.cancel_target(&target);
        let _ = self.admissions.mark_closing(handle);
        Some(token)
    }

    pub(in crate::tui) fn retain_skill_spawn(&mut self, issued: SkillSpawn) {
        self.pending_launches.issued_skills.push(issued);
    }

    pub(in crate::tui) fn pending_skill_token_matches(&self, cleanup: &SkillCleanup) -> bool {
        self.pending_launches.pending_skill_tokens.get(&cleanup.key) == Some(&cleanup.token)
    }

    pub(in crate::tui) fn forget_pending_skill_token(&mut self, cleanup: &SkillCleanup) {
        if self.pending_skill_token_matches(cleanup) {
            self.pending_launches
                .pending_skill_tokens
                .remove(&cleanup.key);
        }
    }

    pub(in crate::tui) fn skill_cleanup_admission_matches(&self, cleanup: &SkillCleanup) -> bool {
        cleanup.handle.generation == cleanup.generation
            && self
                .pending_launches
                .pending_skill_tokens
                .get(&cleanup.key)
                .is_none_or(|token| token == &cleanup.token)
            && self
                .pending_launches
                .authorized_generation(&PendingLaunchTarget::Skill(cleanup.key))
                .is_none_or(|generation| generation == cleanup.generation)
            && self.active_controller(cleanup.handle.tab).is_none()
            && self
                .admissions
                .find_by_tab(cleanup.handle.tab)
                .is_some_and(|entry| {
                    entry.handle == cleanup.handle
                        && entry.kind == AdmissionKind::Skill(cleanup.key)
                        && matches!(
                            entry.phase,
                            AdmissionPhase::Starting | AdmissionPhase::Closing
                        )
                })
    }
}

impl crate::tui::App {
    pub(in crate::tui) fn next_skill_spawn(
        &mut self,
        quitting: bool,
    ) -> Option<ReadySkillSpawn<'_>> {
        let issued = &mut self.brain.pending_launches.issued_skills;
        let index = issued
            .iter()
            .position(|entry| quitting || entry.is_finished())?;
        Some(issued.remove(index).join(self))
    }
}
