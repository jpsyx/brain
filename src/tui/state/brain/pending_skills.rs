use super::BrainPanelState;
use crate::skill_session::{SkillSessionKey, SkillSessionSpec};

#[derive(Debug, Clone)]
pub(crate) struct PendingSkillStart {
    pub(crate) id: u64,
    pub(crate) spec: SkillSessionSpec,
}

#[derive(Debug, Default)]
pub(crate) struct PendingSkillQueue {
    items: Vec<PendingSkillStart>,
    next_id: u64,
}

impl PendingSkillQueue {
    pub(crate) fn new() -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
        }
    }

    pub(crate) fn iter(&self) -> std::slice::Iter<'_, PendingSkillStart> {
        self.items.iter()
    }
}

impl BrainPanelState {
    pub(crate) fn has_pending_skill_starts(&self) -> bool {
        !self.pending_skills.items.is_empty()
    }

    pub(crate) fn has_pending_skill_key(&self, key: SkillSessionKey) -> bool {
        self.pending_skills
            .items
            .iter()
            .any(|pending| pending.spec.key == key)
    }

    pub(crate) fn defer_skill_start(&mut self, spec: &SkillSessionSpec) -> u64 {
        if let Some(existing) = self
            .pending_skills
            .items
            .iter()
            .find(|pending| pending.spec.key == spec.key)
        {
            return existing.id;
        }
        let id = self.pending_skills.next_id;
        self.pending_skills.next_id = self.pending_skills.next_id.saturating_add(1);
        self.pending_skills.items.push(PendingSkillStart {
            id,
            spec: spec.clone(),
        });
        id
    }

    pub(crate) fn take_pending_skill_starts(&mut self) -> Vec<SkillSessionSpec> {
        std::mem::take(&mut self.pending_skills.items)
            .into_iter()
            .map(|pending| pending.spec)
            .collect()
    }

    pub(crate) fn remove_pending_skill_by_id(&mut self, waiting_id: u64) -> bool {
        let before = self.pending_skills.items.len();
        self.pending_skills
            .items
            .retain(|pending| pending.id != waiting_id);
        self.pending_skills.items.len() < before
    }
}
