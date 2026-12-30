use crate::agent::{AgentController, AgentError, AgentObservationRequest};
use crate::state::ReceiverJobId;
use crate::tui::model::SessionTabId;

use super::{
    ReceiverRunObservation, ReceiverRunPoll, ReceiverRunPollError, ReceiverSessionMetadata,
    RemovedReceiverRun, SessionTabKind, SessionTabs,
};

impl SessionTabs {
    pub(in crate::tui::state::brain) fn receiver_run_observations(
        &self,
    ) -> Vec<ReceiverRunObservation> {
        self.tabs
            .iter()
            .filter_map(|tab| match &tab.metadata {
                SessionTabKind::Receiver(receiver) => Some(ReceiverRunObservation {
                    id: tab.id,
                    job_id: receiver.job_id,
                    instance: receiver.instance.clone(),
                    exited: tab.controller.is_alive().is_ok_and(|alive| !alive),
                }),
                SessionTabKind::Manual(_) | SessionTabKind::Skill(_) => None,
            })
            .collect()
    }

    pub(in crate::tui::state::brain) fn poll_receiver_run(
        &self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        instance: &str,
        request: &AgentObservationRequest,
    ) -> Result<ReceiverRunPoll, ReceiverRunPollError> {
        let tab = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .ok_or(ReceiverRunPollError::MissingTab)?;
        let SessionTabKind::Receiver(receiver) = &tab.metadata else {
            return Err(ReceiverRunPollError::IdentityMismatch);
        };
        if receiver.job_id != job_id || receiver.instance != instance {
            return Err(ReceiverRunPollError::IdentityMismatch);
        }
        let exited = tab.controller.is_alive().is_ok_and(|alive| !alive);
        let observation = tab
            .controller
            .observe(request)
            .map_err(ReceiverRunPollError::Observation)?;
        Ok(ReceiverRunPoll {
            exited,
            observation,
        })
    }

    pub(in crate::tui::state::brain) fn attach_receiver_run(
        &mut self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        title: String,
        instance: String,
        controller: AgentController,
    ) {
        assert!(
            !self
                .tabs
                .iter()
                .any(|tab| matches!(&tab.metadata, SessionTabKind::Receiver(_)))
        );
        self.attach_with_id(
            id,
            title,
            SessionTabKind::Receiver(ReceiverSessionMetadata { job_id, instance }),
            controller,
        );
    }

    pub(in crate::tui::state::brain) fn remove_receiver_run(
        &mut self,
        id: SessionTabId,
    ) -> Option<RemovedReceiverRun> {
        let index = self
            .tabs
            .iter()
            .position(|tab| tab.id == id && matches!(&tab.metadata, SessionTabKind::Receiver(_)))?;
        let mut tab = self.tabs.remove(index);
        if let Err(error) = tab.controller.shutdown() {
            crate::logging::log(format!(
                "receiver tab controller shutdown failed detail={error}"
            ));
        }
        let SessionTabKind::Receiver(receiver) = tab.metadata else {
            unreachable!("the located tab was a receiver run")
        };
        Some(RemovedReceiverRun {
            job_id: receiver.job_id,
            instance: receiver.instance,
        })
    }

    pub(in crate::tui::state::brain) fn shutdown_receiver_run(
        &mut self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        instance: &str,
    ) -> Result<bool, AgentError> {
        let Some(controller) = self.receiver_controller_for_shutdown(id, job_id, instance) else {
            return Ok(false);
        };
        controller.shutdown()?;
        Ok(true)
    }

    pub(in crate::tui::state::brain) fn try_shutdown_receiver_run(
        &mut self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        instance: &str,
    ) -> Result<bool, AgentError> {
        let Some(controller) = self.receiver_controller_for_shutdown(id, job_id, instance) else {
            return Ok(false);
        };
        controller.shutdown_interactive()
    }

    pub(in crate::tui::state::brain) fn receiver_controller_for_shutdown(
        &mut self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        instance: &str,
    ) -> Option<&mut AgentController> {
        let tab = self.tabs.iter_mut().find(|tab| tab.id == id)?;
        let SessionTabKind::Receiver(receiver) = &tab.metadata else {
            return None;
        };
        if receiver.job_id != job_id || receiver.instance != instance {
            return None;
        }
        Some(&mut tab.controller)
    }

    pub(in crate::tui::state::brain) fn remove_shutdown_receiver_run(
        &mut self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        instance: &str,
    ) -> Option<RemovedReceiverRun> {
        let index = self.tabs.iter().position(|tab| {
            tab.id == id
                && matches!(
                    &tab.metadata,
                    SessionTabKind::Receiver(receiver)
                        if receiver.job_id == job_id && receiver.instance == instance
                )
        })?;
        let tab = self.tabs.remove(index);
        let SessionTabKind::Receiver(receiver) = tab.metadata else {
            unreachable!("the located tab was an exact receiver run")
        };
        Some(RemovedReceiverRun {
            job_id: receiver.job_id,
            instance: receiver.instance,
        })
    }

    pub(in crate::tui::state::brain) fn detach_receiver_run_controller(
        &mut self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        instance: &str,
    ) -> Option<AgentController> {
        let index = self.tabs.iter().position(|tab| {
            tab.id == id
                && matches!(
                    &tab.metadata,
                    SessionTabKind::Receiver(receiver)
                        if receiver.job_id == job_id && receiver.instance == instance
                )
        })?;
        let tab = self.tabs.remove(index);
        Some(tab.controller)
    }

    #[cfg(test)]
    pub(in crate::tui::state::brain) fn receiver_run_controller(
        &self,
        id: SessionTabId,
    ) -> Option<&AgentController> {
        self.tabs.iter().find_map(|tab| match &tab.metadata {
            SessionTabKind::Receiver(_) if tab.id == id => Some(&tab.controller),
            SessionTabKind::Receiver(_) | SessionTabKind::Manual(_) | SessionTabKind::Skill(_) => {
                None
            }
        })
    }
}
