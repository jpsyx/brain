//! Failed session retry registry storing only identity, title, and safe cause.
//! Never retains prior manual user payloads, receiver jobs, or stale targets.

use crate::manual_session::ManualSessionId;
use crate::skill_session::SkillSessionKey;

/// Which failed interactive session can be retried from the palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FailedSessionTarget {
    Main,
    Additional(ManualSessionId),
    Skill(SkillSessionKey),
}

/// One retryable failed session entry (metadata + safe cause only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FailedSessionRetryEntry {
    pub(crate) id: u64,
    pub(crate) target: FailedSessionTarget,
    pub(crate) title: String,
    pub(crate) safe_cause: String,
}

#[derive(Default)]
pub(crate) struct FailedSessionRegistry {
    next_id: u64,
    entries: Vec<FailedSessionRetryEntry>,
}

impl FailedSessionRegistry {
    pub(crate) fn record(
        &mut self,
        target: FailedSessionTarget,
        title: impl Into<String>,
        safe_cause: impl Into<String>,
    ) -> u64 {
        self.entries.retain(|entry| entry.target != target);
        self.next_id = self.next_id.saturating_add(1);
        let id = self.next_id;
        self.entries.push(FailedSessionRetryEntry {
            id,
            target,
            title: title.into(),
            safe_cause: safe_cause.into(),
        });
        id
    }

    pub(crate) fn clear_target(&mut self, target: &FailedSessionTarget) {
        self.entries.retain(|entry| &entry.target != target);
    }

    pub(crate) fn retain<F: FnMut(&FailedSessionRetryEntry) -> bool>(&mut self, f: F) {
        self.entries.retain(f);
    }

    #[must_use]
    pub(crate) fn entries(&self) -> &[FailedSessionRetryEntry] {
        &self.entries
    }

    pub(crate) fn take_by_id(&mut self, id: u64) -> Option<FailedSessionRetryEntry> {
        let idx = self.entries.iter().position(|entry| entry.id == id)?;
        Some(self.entries.remove(idx))
    }
}
