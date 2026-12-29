//! Ordered, generation-pinned session admissions separated from controller storage.

use crate::manual_session::ManualSessionId;
use crate::skill_session::SkillSessionKey;
use crate::state::ReceiverJobId;
use crate::tui::model::{BrainTab, SessionHandle, SessionTabId};

/// Lifecycle phase of an admitted visible tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdmissionPhase {
    Starting,
    Live,
    Closing,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StoppedNote {
    pub(crate) text: String,
    pub(crate) reopens: bool,
}

/// Logical owner of one admitted tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AdmissionKind {
    Main,
    Manual(ManualSessionId),
    Skill(SkillSessionKey),
    Receiver(ReceiverJobId),
}

/// One admitted tab entry in the brain panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AdmissionRecord {
    pub(crate) handle: SessionHandle,
    pub(crate) kind: AdmissionKind,
    pub(crate) title: String,
    pub(crate) phase: AdmissionPhase,
    pub(crate) note: Option<StoppedNote>,
}

/// Checked admission errors; counters are never mutated on error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdmissionError {
    GenerationExhausted,
    TabIdExhausted,
    DuplicateTarget,
    MissingHandle,
}

/// Single owner of ordered session admissions and monotonic generation / tab-id counters.
#[derive(Debug)]
pub(crate) struct AdmissionRegistry {
    next_generation: u64,
    next_tab_id: u32,
    entries: Vec<AdmissionRecord>,
    detached_cleanup: Vec<SessionHandle>,
}

impl Default for AdmissionRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl AdmissionRegistry {
    #[must_use]
    pub(crate) const fn new() -> Self {
        Self {
            next_generation: 1,
            next_tab_id: 1,
            entries: Vec::new(),
            detached_cleanup: Vec::new(),
        }
    }

    #[must_use]
    pub(crate) fn entries(&self) -> &[AdmissionRecord] {
        &self.entries
    }

    #[allow(dead_code)] // Consumed by Tasks 12/14/17 close & cleanup transitions.
    #[must_use]
    pub(crate) fn detached_cleanup(&self) -> &[SessionHandle] {
        &self.detached_cleanup
    }

    #[must_use]
    pub(crate) const fn next_generation(&self) -> u64 {
        self.next_generation
    }

    /// Allocate the next checked monotonic launch generation from this
    /// registry so `PendingLaunchTable` and `AdmissionRegistry` share one
    /// single monotonic generation source.
    pub(crate) fn allocate_generation(&mut self) -> Result<u64, AdmissionError> {
        let generation = self.next_generation;
        self.next_generation = generation
            .checked_add(1)
            .ok_or(AdmissionError::GenerationExhausted)?;
        Ok(generation)
    }

    #[must_use]
    pub(crate) const fn next_tab_id(&self) -> u32 {
        self.next_tab_id
    }

    #[must_use]
    pub(crate) const fn can_allocate_tab_id(&self) -> bool {
        self.next_tab_id.checked_add(1).is_some()
    }

    #[must_use]
    pub(crate) fn find_by_tab(&self, tab: BrainTab) -> Option<&AdmissionRecord> {
        self.entries.iter().find(|entry| entry.handle.tab == tab)
    }

    #[must_use]
    pub(crate) fn find_by_kind(&self, kind: &AdmissionKind) -> Option<&AdmissionRecord> {
        self.entries.iter().find(|entry| entry.kind == *kind)
    }

    #[must_use]
    pub(crate) fn handle_for_tab(&self, tab: BrainTab) -> Option<SessionHandle> {
        self.find_by_tab(tab).map(|entry| entry.handle)
    }

    #[must_use]
    pub(crate) fn has_receiver(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| matches!(entry.kind, AdmissionKind::Receiver(_)))
    }

    #[cfg(test)]
    pub(crate) const fn set_next_generation_for_test(&mut self, next: u64) {
        self.next_generation = next;
    }

    #[cfg(test)]
    pub(crate) const fn set_next_tab_id_for_test(&mut self, next: u32) {
        self.next_tab_id = next;
    }

    /// Admit the Main session tab, committing the checked generation counter atomically.
    pub(crate) fn admit_main(
        &mut self,
        title: impl Into<String>,
    ) -> Result<SessionHandle, AdmissionError> {
        if self
            .entries
            .iter()
            .any(|entry| entry.kind == AdmissionKind::Main)
        {
            return Err(AdmissionError::DuplicateTarget);
        }
        let generation = self.next_generation;
        let next_gen = generation
            .checked_add(1)
            .ok_or(AdmissionError::GenerationExhausted)?;
        let handle = SessionHandle {
            tab: BrainTab::Main,
            generation,
        };
        self.next_generation = next_gen;
        self.entries.push(AdmissionRecord {
            handle,
            kind: AdmissionKind::Main,
            title: title.into(),
            phase: AdmissionPhase::Starting,
            note: None,
        });
        Ok(handle)
    }

    /// Reserve both a checked `SessionTabId` and checked generation for a non-Main tab.
    pub(crate) fn admit_session(
        &mut self,
        kind: AdmissionKind,
        title: impl Into<String>,
    ) -> Result<SessionHandle, AdmissionError> {
        if kind == AdmissionKind::Main {
            return self.admit_main(title);
        }
        if self.entries.iter().any(|entry| entry.kind == kind) {
            return Err(AdmissionError::DuplicateTarget);
        }
        let generation = self.next_generation;
        let next_gen = generation
            .checked_add(1)
            .ok_or(AdmissionError::GenerationExhausted)?;
        let raw_id = self.next_tab_id;
        let next_id = raw_id
            .checked_add(1)
            .ok_or(AdmissionError::TabIdExhausted)?;
        let handle = SessionHandle {
            tab: BrainTab::Session(SessionTabId(raw_id)),
            generation,
        };
        // Commit both counters together only after all checks pass.
        self.next_generation = next_gen;
        self.next_tab_id = next_id;
        self.entries.push(AdmissionRecord {
            handle,
            kind,
            title: title.into(),
            phase: AdmissionPhase::Starting,
            note: None,
        });
        Ok(handle)
    }

    /// Advance the existing Main tab's generation atomically so the admitted
    /// handle, authorized pending target, and Main request queue never diverge.
    pub(crate) fn advance_main_generation(&mut self) -> Result<SessionHandle, AdmissionError> {
        let generation = self.next_generation;
        let next_gen = generation
            .checked_add(1)
            .ok_or(AdmissionError::GenerationExhausted)?;
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.kind == AdmissionKind::Main)
            .ok_or(AdmissionError::MissingHandle)?;
        self.next_generation = next_gen;
        entry.handle.generation = generation;
        Ok(entry.handle)
    }

    pub(crate) fn set_note(&mut self, handle: SessionHandle, note: StoppedNote) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.handle == handle) {
            entry.note = Some(note);
        }
    }

    pub(crate) fn mark_stopped(&mut self, handle: SessionHandle) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.handle == handle) {
            entry.phase = AdmissionPhase::Stopped;
        }
    }

    pub(crate) fn mark_starting(&mut self, tab: BrainTab) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.handle.tab == tab && entry.phase == AdmissionPhase::Stopped)
        {
            entry.phase = AdmissionPhase::Starting;
        }
    }

    pub(crate) fn mark_live(&mut self, handle: SessionHandle) -> Result<(), AdmissionError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.handle == handle)
            .ok_or(AdmissionError::MissingHandle)?;
        entry.phase = AdmissionPhase::Live;
        entry.note = None;
        Ok(())
    }

    #[allow(dead_code)] // Consumed by Tasks 12/14/17 close transitions.
    pub(crate) fn mark_closing(&mut self, handle: SessionHandle) -> Result<(), AdmissionError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.handle == handle)
            .ok_or(AdmissionError::MissingHandle)?;
        entry.phase = AdmissionPhase::Closing;
        Ok(())
    }

    pub(crate) fn rename(
        &mut self,
        handle: SessionHandle,
        title: impl Into<String>,
    ) -> Result<(), AdmissionError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.handle == handle)
            .ok_or(AdmissionError::MissingHandle)?;
        entry.title = title.into();
        Ok(())
    }

    /// Remove an admitted tab completely (never reusing its generation or tab ID).
    pub(crate) fn remove(&mut self, handle: SessionHandle) -> Option<AdmissionRecord> {
        let pos = self
            .entries
            .iter()
            .position(|entry| entry.handle == handle)?;
        Some(self.entries.remove(pos))
    }

    /// Detach a closing/failed tab into background cleanup so it is no longer projected.
    pub(crate) fn detach_cleanup(&mut self, handle: SessionHandle) -> Option<AdmissionRecord> {
        let record = self.remove(handle)?;
        self.detached_cleanup.push(handle);
        Some(record)
    }

    /// Complete background cleanup for a detached handle.
    #[allow(dead_code)] // Consumed by Tasks 12/14/17 detached cleanup completion.
    pub(crate) fn finish_detached_cleanup(&mut self, handle: SessionHandle) -> bool {
        if let Some(pos) = self
            .detached_cleanup
            .iter()
            .position(|item| *item == handle)
        {
            self.detached_cleanup.remove(pos);
            true
        } else {
            false
        }
    }
}
