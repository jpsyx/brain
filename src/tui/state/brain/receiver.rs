use super::admission::{AdmissionKind, AdmissionPhase};
use crate::agent::{AgentController, AgentError};
use crate::state::ReceiverJobId;
use crate::tui::model::{BrainTab, SessionHandle, SessionTabId};

use super::{
    BrainPanelState, ReceiverRunObservation, ReceiverRunPoll, ReceiverRunPollError,
    ReceiverRunReservation, ReceiverRunTabError, RemovedReceiverRun,
};

impl BrainPanelState {
    #[must_use]
    pub(crate) fn receiver_run_observations(&self) -> Vec<ReceiverRunObservation> {
        self.session_tabs
            .receiver_run_observations()
            .into_iter()
            .chain(self.stopping_receiver_observations())
            .collect()
    }

    pub(crate) fn poll_receiver_run(
        &self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        instance: &str,
        request: &crate::agent::AgentObservationRequest,
    ) -> Result<ReceiverRunPoll, ReceiverRunPollError> {
        self.session_tabs
            .poll_receiver_run(id, job_id, instance, request)
    }

    /// Keep the controller in the receiver launch guard through allocation
    /// and the final durable owner check. Installation cannot reject it later.
    pub(crate) fn allocate_admitted_receiver_run(
        &mut self,
        handle: SessionHandle,
        job_id: ReceiverJobId,
    ) -> Option<AdmittedReceiverSlot<'_>> {
        let BrainTab::Session(id) = handle.tab else {
            return None;
        };
        if !self.receiver_destination_matches(handle, job_id, AdmissionPhase::Starting)
            || !self.receiver_run_observations().is_empty()
        {
            return None;
        }
        Some(AdmittedReceiverSlot {
            brain: self,
            handle,
            id,
            job_id,
        })
    }

    pub(crate) fn receiver_destination_matches(
        &self,
        handle: SessionHandle,
        job_id: ReceiverJobId,
        phase: AdmissionPhase,
    ) -> bool {
        matches!(handle.tab, BrainTab::Session(id) if self.session_tabs.controller(id).is_none())
            && self
                .admissions
                .find_by_tab(handle.tab)
                .is_some_and(|entry| {
                    entry.handle == handle
                        && entry.kind == AdmissionKind::Receiver(job_id)
                        && entry.phase == phase
                })
    }

    #[cfg(test)]
    pub(crate) fn add_receiver_run(
        &mut self,
        job_id: ReceiverJobId,
        title: String,
        instance: String,
        mut controller: AgentController,
    ) -> Result<SessionTabId, ReceiverRunTabError> {
        let reservation = match self.reserve_receiver_run() {
            Ok(reservation) => reservation,
            Err(error) => {
                crate::logging::log("receiver tab reservation failed");
                if let Err(shutdown_error) = controller.shutdown() {
                    crate::logging::log(format!(
                        "receiver tab controller shutdown failed detail={shutdown_error}"
                    ));
                }
                return Err(error);
            }
        };
        Ok(self.insert_reserved_receiver_run(&reservation, job_id, title, instance, controller))
    }

    pub(crate) fn reserve_receiver_run(
        &self,
    ) -> Result<ReceiverRunReservation, ReceiverRunTabError> {
        if self.admissions.has_receiver() {
            return Err(ReceiverRunTabError::AlreadyRunning);
        }
        if !self.admissions.can_allocate_tab_id()
            || self.admissions.next_generation().checked_add(1).is_none()
        {
            return Err(ReceiverRunTabError::IdExhausted);
        }
        Ok(ReceiverRunReservation {
            id: SessionTabId(self.admissions.next_tab_id()),
        })
    }

    pub(crate) fn insert_reserved_receiver_run(
        &mut self,
        reservation: &ReceiverRunReservation,
        job_id: ReceiverJobId,
        title: String,
        instance: String,
        controller: AgentController,
    ) -> SessionTabId {
        assert!(!self.admissions.has_receiver());
        let handle = self
            .admissions
            .admit_session(
                super::admission::AdmissionKind::Receiver(job_id),
                title.clone(),
            )
            .expect("reserved receiver run must admit cleanly");
        assert_eq!(
            handle.tab,
            crate::tui::model::BrainTab::Session(reservation.id)
        );
        let _ = self.admissions.mark_live(handle);
        self.session_tabs
            .attach_receiver_run(reservation.id, job_id, title, instance, controller);
        reservation.id
    }

    pub(crate) fn remove_receiver_run(&mut self, id: SessionTabId) -> Option<RemovedReceiverRun> {
        let removed = self.session_tabs.remove_receiver_run(id)?;
        if let Some(handle) = self
            .admissions
            .handle_for_tab(crate::tui::model::BrainTab::Session(id))
        {
            self.admissions.remove(handle);
        }
        Some(removed)
    }

    pub(crate) fn detach_receiver_run_controller(
        &mut self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        instance: &str,
    ) -> Option<AgentController> {
        let controller = self
            .session_tabs
            .detach_receiver_run_controller(id, job_id, instance)?;
        if let Some(handle) = self
            .admissions
            .handle_for_tab(crate::tui::model::BrainTab::Session(id))
        {
            self.admissions.detach_cleanup(handle);
        }
        Some(controller)
    }

    pub(crate) fn shutdown_receiver_run(
        &mut self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        instance: &str,
    ) -> Result<bool, AgentError> {
        if self.is_refused_stopping(crate::tui::model::BrainTab::Session(id)) {
            return Err(AgentError::Transport(
                "refused receiver is still stopping".to_owned(),
            ));
        }
        self.session_tabs
            .shutdown_receiver_run(id, job_id, instance)
    }

    pub(crate) fn mark_receiver_closing(
        &mut self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        instance: &str,
    ) {
        let Some(entry) = self.admissions.find_by_tab(BrainTab::Session(id)) else {
            return;
        };
        if entry.kind == AdmissionKind::Receiver(job_id)
            && self
                .session_tabs
                .receiver_controller_for_shutdown(id, job_id, instance)
                .is_some()
        {
            let _ = self.admissions.mark_closing(entry.handle);
        }
    }

    pub(crate) fn try_shutdown_receiver_run(
        &mut self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        instance: &str,
    ) -> Result<bool, AgentError> {
        if self.is_refused_stopping(crate::tui::model::BrainTab::Session(id)) {
            return Err(AgentError::Transport(
                "refused receiver is still stopping".to_owned(),
            ));
        }
        self.session_tabs
            .try_shutdown_receiver_run(id, job_id, instance)
    }

    /// The original controller can outlive its admission during a deferred
    /// recovery handoff. Removing it must leave a replacement generation alone.
    pub(crate) fn remove_shutdown_recovery_run(
        &mut self,
        handle: SessionHandle,
        job_id: ReceiverJobId,
        instance: &str,
    ) -> Option<RemovedReceiverRun> {
        let BrainTab::Session(id) = handle.tab else {
            return None;
        };
        let removed = self
            .session_tabs
            .remove_shutdown_receiver_run(id, job_id, instance)?;
        self.admissions.remove(handle);
        Some(removed)
    }

    pub(crate) fn remove_shutdown_receiver_run(
        &mut self,
        id: SessionTabId,
        job_id: ReceiverJobId,
        instance: &str,
    ) -> Option<RemovedReceiverRun> {
        let removed = self
            .session_tabs
            .remove_shutdown_receiver_run(id, job_id, instance)?;
        if let Some(handle) = self
            .admissions
            .handle_for_tab(crate::tui::model::BrainTab::Session(id))
        {
            self.admissions.remove(handle);
        }
        Some(removed)
    }

    #[must_use]
    #[cfg(test)]
    pub(crate) fn receiver_run_controller(&self, id: SessionTabId) -> Option<&AgentController> {
        self.session_tabs.receiver_run_controller(id)
    }
}

pub(crate) struct AdmittedReceiverSlot<'a> {
    brain: &'a mut BrainPanelState,
    handle: SessionHandle,
    id: SessionTabId,
    job_id: ReceiverJobId,
}

impl AdmittedReceiverSlot<'_> {
    pub(crate) fn install(
        self,
        title: String,
        instance: String,
        controller: AgentController,
    ) -> SessionTabId {
        self.brain
            .admissions
            .mark_live(self.handle)
            .expect("exclusive, checked receiver slot");
        self.brain.session_tabs.attach_receiver_run(
            self.id,
            self.job_id,
            title,
            instance,
            controller,
        );
        self.id
    }
}
