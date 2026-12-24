use crate::agent::AgentController;
use crate::manual_session::{ManualSessionId, ManualSessionRecord};
use crate::tui::app_brain::launch::arrival::{ExitedPanel, SessionStartup};
use crate::tui::model::SessionTabId;

#[cfg(test)]
use super::RemovedManualSession;
use super::{ManualSessionObservation, ManualTabMetadata, SessionTabKind, SessionTabs};

impl SessionTabs {
    pub(in crate::tui::state::brain) fn attach_manual_session(
        &mut self,
        id: SessionTabId,
        record: ManualSessionRecord,
        controller: AgentController,
        resumed_session_id: Option<String>,
    ) {
        self.attach_with_id(
            id,
            record.name.as_str().to_owned(),
            SessionTabKind::Manual(ManualTabMetadata {
                id: record.id,
                resumed_session_id,
                startup: SessionStartup::default(),
            }),
            controller,
        );
    }

    #[cfg(test)]
    pub(in crate::tui::state::brain) fn remove_manual_session(
        &mut self,
        id: SessionTabId,
    ) -> Option<RemovedManualSession> {
        let index = self
            .tabs
            .iter()
            .position(|tab| tab.id == id && matches!(tab.metadata, SessionTabKind::Manual(_)))?;
        let mut tab = self.tabs.remove(index);
        if let Err(error) = tab.controller.shutdown() {
            crate::logging::log(format!(
                "manual session tab removal shutdown failed error={error}"
            ));
        }
        let SessionTabKind::Manual(manual) = tab.metadata else {
            unreachable!("the located tab was a manual session")
        };
        Some(RemovedManualSession { id: manual.id })
    }

    /// Detach the controller for a manual session tab without shutting it down
    /// or touching `AdmissionRegistry`, so failed-shutdown retention or deferred
    /// DB cleanup can keep the tab in `AdmissionPhase::Closing`.
    pub(in crate::tui::state::brain) fn take_manual_controller_only(
        &mut self,
        id: SessionTabId,
    ) -> Option<AgentController> {
        let index = self
            .tabs
            .iter()
            .position(|tab| tab.id == id && matches!(tab.metadata, SessionTabKind::Manual(_)))?;
        let tab = self.tabs.remove(index);
        Some(tab.controller)
    }

    pub(in crate::tui::state::brain) fn replace_manual_controller(
        &mut self,
        id: SessionTabId,
        record: &ManualSessionRecord,
        mut controller: AgentController,
        resumed_session_id: Option<String>,
    ) -> anyhow::Result<()> {
        let Some(tab) = self.tabs.iter_mut().find(|tab| {
            tab.id == id
                && matches!(&tab.metadata, SessionTabKind::Manual(manual) if manual.id == record.id)
        }) else {
            if let Err(error) = controller.shutdown() {
                crate::logging::log(format!(
                    "manual session replacement orphan shutdown failed error={error}"
                ));
            }
            crate::logging::log("manual session replace rejected: tab identity changed");
            anyhow::bail!("manual tab identity changed");
        };
        if let Err(error) = tab.controller.shutdown() {
            crate::logging::log(format!(
                "manual session replace old controller shutdown failed error={error}"
            ));
            if let Err(orphan_error) = controller.shutdown() {
                crate::logging::log(format!(
                    "manual session replacement orphan shutdown failed error={orphan_error}"
                ));
            }
            return Err(error.into());
        }
        tab.controller = controller;
        tab.metadata = SessionTabKind::Manual(ManualTabMetadata {
            id: record.id.clone(),
            resumed_session_id,
            startup: SessionStartup::default(),
        });
        Ok(())
    }

    pub(in crate::tui::state::brain) fn manual_session_id(
        &self,
        id: SessionTabId,
    ) -> Option<&ManualSessionId> {
        self.tabs.iter().find_map(|tab| match &tab.metadata {
            SessionTabKind::Manual(manual) if tab.id == id => Some(&manual.id),
            SessionTabKind::Manual(_) | SessionTabKind::Skill(_) | SessionTabKind::Receiver(_) => {
                None
            }
        })
    }

    pub(in crate::tui::state::brain) fn rename_manual_session(
        &mut self,
        id: SessionTabId,
        record: &ManualSessionRecord,
    ) -> anyhow::Result<()> {
        let Some(tab) = self.tabs.iter_mut().find(|tab| {
            tab.id == id
                && matches!(&tab.metadata, SessionTabKind::Manual(manual) if manual.id == record.id)
        }) else {
            anyhow::bail!("manual tab identity changed");
        };
        record.name.as_str().clone_into(&mut tab.title);
        Ok(())
    }

    pub(in crate::tui::state::brain) fn record_manual_restore_failed(&mut self, id: SessionTabId) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id)
            && let SessionTabKind::Manual(manual) = &mut tab.metadata
        {
            manual.startup = SessionStartup::Failed;
        }
    }

    pub(in crate::tui::state::brain) fn arm_manual_startup(
        &mut self,
        id: SessionTabId,
        now: std::time::Instant,
    ) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id)
            && let SessionTabKind::Manual(manual) = &mut tab.metadata
        {
            manual.startup = SessionStartup::starting(now);
        }
    }

    pub(in crate::tui::state::brain) fn manual_exit_decision(
        &mut self,
        observation: &ManualSessionObservation,
        now: std::time::Instant,
    ) -> Option<ExitedPanel> {
        let tab = self.tabs.iter_mut().find(|tab| tab.id == observation.id)?;
        let SessionTabKind::Manual(manual) = &mut tab.metadata else {
            return None;
        };
        manual.startup.observe_with_evidence(
            observation.exit_observation,
            observation.resumed_session_id.as_deref(),
            false,
            now,
        )
    }

    pub(in crate::tui::state::brain) fn manual_session_observations(
        &self,
    ) -> Vec<ManualSessionObservation> {
        self.tabs
            .iter()
            .filter_map(|tab| match &tab.metadata {
                SessionTabKind::Manual(manual) => Some(ManualSessionObservation {
                    id: tab.id,
                    manual_session_id: manual.id.clone(),
                    resumed_session_id: manual.resumed_session_id.clone(),
                    exit_observation: tab.controller.exit_observation(),
                }),
                SessionTabKind::Skill(_) | SessionTabKind::Receiver(_) => None,
            })
            .collect()
    }
}
