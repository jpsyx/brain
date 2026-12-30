//! Shared insertion order and kind-specific ownership for additional session tabs.

use crate::agent::{AgentController, AgentError, AgentObservationError, AgentObservationResult};
use crate::manual_session::ManualSessionId;
use crate::skill_session::SkillSessionKey;
use crate::state::ReceiverJobId;
use crate::tui::model::{SessionHandle, SessionTabId};

mod manual;
mod receiver;
mod skill;

struct SkillSessionMetadata {
    key: SkillSessionKey,
    token: String,
}

struct ReceiverSessionMetadata {
    job_id: ReceiverJobId,
    instance: String,
}

enum SessionTabKind {
    Manual(ManualTabMetadata),
    Skill(SkillSessionMetadata),
    Receiver(ReceiverSessionMetadata),
}

struct ManualTabMetadata {
    id: ManualSessionId,
    resumed_session_id: Option<String>,
    startup: crate::tui::app_brain::launch::arrival::SessionStartup,
}

/// Typed target for closing either an admitted session tab or a waiting skill
/// request that has not yet been admitted into a tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CloseTarget {
    Tab(SessionHandle),
    Waiting(u64),
}

pub(crate) const RECEIVER_CLOSE_WARNING: &str =
    "Cancel this request and notify the sender if unanswered";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SessionPaletteEntry {
    pub(crate) id: SessionTabId,
    pub(crate) title: String,
    pub(crate) slot: Option<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SessionRenameEntry {
    pub(crate) id: Option<SessionTabId>,
    pub(crate) title: String,
    pub(crate) renameable: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SessionCloseEntry {
    pub(crate) target: CloseTarget,
    pub(crate) slot: Option<usize>,
    pub(crate) title: String,
    pub(crate) warning: Option<&'static str>,
}

impl SessionPaletteEntry {
    pub(crate) fn new(id: SessionTabId, title: &str) -> Self {
        Self {
            id,
            title: title.to_owned(),
            slot: None,
        }
    }

    pub(crate) fn with_slot(id: SessionTabId, title: &str, slot: usize) -> Self {
        Self {
            id,
            title: title.to_owned(),
            slot: Some(slot),
        }
    }
}

#[cfg(test)]
pub(crate) struct RemovedManualSession {
    pub(crate) id: ManualSessionId,
}

pub(crate) struct ManualSessionObservation {
    pub(crate) id: SessionTabId,
    pub(crate) manual_session_id: ManualSessionId,
    pub(crate) resumed_session_id: Option<String>,
    pub(crate) exit_observation: crate::agent::ChildExitObservation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ManualSessionTabIdExhausted;

impl std::fmt::Display for ManualSessionTabIdExhausted {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("manual-session tab identity exhausted")
    }
}

impl std::error::Error for ManualSessionTabIdExhausted {}

struct SessionTab {
    id: SessionTabId,
    title: String,
    metadata: SessionTabKind,
    controller: AgentController,
}

pub(crate) struct RemovedSkillSession {
    pub(crate) key: crate::skill_session::SkillSessionKey,
    pub(crate) token: String,
    pub(crate) controller: AgentController,
}

pub(crate) struct SkillSessionObservation {
    pub(crate) id: SessionTabId,
    pub(crate) key: crate::skill_session::SkillSessionKey,
    pub(crate) title: String,
    pub(crate) token: String,
    pub(crate) exited: bool,
}

pub(crate) struct RemovedReceiverRun {
    pub(crate) job_id: ReceiverJobId,
    pub(crate) instance: String,
}

pub(crate) struct ReceiverRunObservation {
    pub(crate) id: SessionTabId,
    pub(crate) job_id: ReceiverJobId,
    pub(crate) instance: String,
    pub(crate) exited: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReceiverRunPollError {
    MissingTab,
    IdentityMismatch,
    Observation(AgentObservationError),
}

pub(crate) struct ReceiverRunPoll {
    pub(crate) exited: bool,
    pub(crate) observation: AgentObservationResult,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SkillSessionTabIdExhausted;

#[cfg(test)]
impl std::fmt::Display for SkillSessionTabIdExhausted {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("skill-session tab identity exhausted")
    }
}

#[cfg(test)]
impl std::error::Error for SkillSessionTabIdExhausted {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ReceiverRunTabError {
    AlreadyRunning,
    IdExhausted,
}

pub(crate) struct ReceiverRunReservation {
    pub(super) id: SessionTabId,
}

impl std::fmt::Display for ReceiverRunTabError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyRunning => formatter.write_str("a receiver run is already active"),
            Self::IdExhausted => formatter.write_str("receiver-run tab identity exhausted"),
        }
    }
}

impl std::error::Error for ReceiverRunTabError {}

#[derive(Default)]
pub(super) struct SessionTabs {
    tabs: Vec<SessionTab>,
}

impl SessionTabs {
    pub(super) fn controllers(&self) -> impl Iterator<Item = (SessionTabId, &AgentController)> {
        self.tabs.iter().map(|tab| (tab.id, &tab.controller))
    }

    fn attach_with_id(
        &mut self,
        id: SessionTabId,
        title: String,
        metadata: SessionTabKind,
        controller: AgentController,
    ) {
        debug_assert!(
            !self.tabs.iter().any(|tab| tab.id == id),
            "controller attached twice for the same SessionTabId"
        );
        self.tabs.push(SessionTab {
            id,
            title,
            metadata,
            controller,
        });
    }

    pub(super) fn controller(&self, id: SessionTabId) -> Option<&AgentController> {
        self.tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| &tab.controller)
    }

    pub(super) fn controller_mut(&mut self, id: SessionTabId) -> Option<&mut AgentController> {
        self.tabs
            .iter_mut()
            .find(|tab| tab.id == id)
            .map(|tab| &mut tab.controller)
    }

    pub(super) fn live_skill_tokens(&self) -> Vec<String> {
        self.tabs
            .iter()
            .filter_map(|tab| match &tab.metadata {
                SessionTabKind::Skill(skill) => Some(skill.token.clone()),
                _ => None,
            })
            .collect()
    }

    pub(super) fn shutdown_controllers(
        &mut self,
    ) -> (
        Vec<AgentError>,
        Vec<super::pending::RetainedFailedController>,
    ) {
        let mut errors = Vec::new();
        let mut failed_retained = Vec::new();
        let mut kept = Vec::with_capacity(self.tabs.len());
        for mut tab in std::mem::take(&mut self.tabs) {
            let shutdown_err = tab.controller.shutdown().err();
            let pending = tab.controller.has_pending_cleanup();
            if shutdown_err.is_some() || pending {
                if let Some(error) = shutdown_err {
                    errors.push(error);
                } else {
                    errors.push(AgentError::Frontend(format!(
                        "session tab {} still has pending cleanup after shutdown",
                        tab.title
                    )));
                }
                match &tab.metadata {
                    SessionTabKind::Manual(manual) => {
                        failed_retained.push(super::pending::RetainedFailedController {
                            target: super::pending::PendingLaunchTarget::Additional(
                                manual.id.as_str().to_owned(),
                            ),
                            controller: tab.controller,
                            manual_cleanup: None,
                            skill_cleanup: None,
                        });
                        continue;
                    }
                    SessionTabKind::Skill(skill) => {
                        failed_retained.push(super::pending::RetainedFailedController {
                            target: super::pending::PendingLaunchTarget::Skill(skill.key),
                            controller: tab.controller,
                            manual_cleanup: None,
                            skill_cleanup: None,
                        });
                        continue;
                    }
                    SessionTabKind::Receiver(_) => {}
                }
            }
            kept.push(tab);
        }
        self.tabs = kept;
        (errors, failed_retained)
    }
}

/// The complete tab stays owned while its controller stops on a worker.
pub(super) struct SuspendedSession(SessionTab);
impl SuspendedSession {
    pub(super) fn controller_mut(&mut self) -> &mut AgentController {
        &mut self.0.controller
    }
}
impl SessionTabs {
    pub(super) fn suspend(&mut self, id: SessionTabId) -> Option<SuspendedSession> {
        let index = self.tabs.iter().position(|tab| tab.id == id)?;
        Some(SuspendedSession(self.tabs.remove(index)))
    }
    pub(super) fn restore(&mut self, tab: SuspendedSession) {
        self.tabs.push(tab.0);
    }
}
