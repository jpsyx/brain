//! Confirm the recovery observation before replacing its Starting admission.

use crate::state::ReceiverLaunchObservation;
use crate::tui::App;
use crate::tui::model::{BrainTab, SessionTabId};
use crate::tui::receiver::attachments::PreparedReceiverAttachments;
use crate::tui::receiver::{ActiveReceiverRun, SpawnedRecoveryRun, SpawnedRecoveryStage};
use crate::tui::state::{AdmissionKind, AdmissionPhase};

use super::super::super::{admission::receiver_tab_title, diag, preparation::PreparationGate};
use super::super::RecoveryOwnerDecision;

pub(super) enum Step {
    Deferred,
    Cleanup,
    Active(SessionTabId),
}

impl SpawnedRecoveryRun {
    pub(in crate::tui::app_brain::receiver) fn into_active(
        self,
        tab_id: SessionTabId,
    ) -> ActiveReceiverRun {
        ActiveReceiverRun {
            claim: self.claimed.claim,
            attribution: self.attribution,
            tab_id,
            local_stop_pending: false,
            _attachments: PreparedReceiverAttachments::empty(),
        }
    }
}

impl App {
    pub(super) fn recovery_activation(&mut self, run: &mut SpawnedRecoveryRun) -> Step {
        match run.stage {
            SpawnedRecoveryStage::PostSpawnOwner(_) => {
                if !self.starting_recovery_is_current(run) {
                    return Step::Cleanup;
                }
                let owner = match self.recovery_owner_decision(&run.claimed) {
                    RecoveryOwnerDecision::Current(owner) => owner,
                    RecoveryOwnerDecision::StoreUnavailable => {
                        diag::note_edge(
                            &run.claimed.claim.job().id().to_string(),
                            "recovery-activation",
                            "store-unavailable",
                        );
                        return Step::Deferred;
                    }
                    RecoveryOwnerDecision::Lost => {
                        diag::note("recovery-activation", "owner-lost");
                        return Step::Cleanup;
                    }
                };
                #[cfg(test)]
                self.receiver.run_launch_boundary_hook(
                    crate::tui::receiver::ReceiverLaunchBoundary::RecoveryLaunchCommit,
                );
                if let Err(step) = self.confirm_recovery_launch(run, owner.observed_at_unix_ms()) {
                    return step;
                }
                if !self.starting_recovery_is_current(run) || !self.allocate_recovery(run) {
                    return Step::Cleanup;
                }
            }
            SpawnedRecoveryStage::PostAllocationOwner(_) => {}
            SpawnedRecoveryStage::CleanupDetached(_)
            | SpawnedRecoveryStage::CleanupTabbed(_)
            | SpawnedRecoveryStage::CleanupTabRemoved => return Step::Cleanup,
        }
        let SpawnedRecoveryStage::PostAllocationOwner(tab_id) = run.stage else {
            unreachable!("successful allocation installed the recovery tab");
        };
        if !self.receiver.is_enabled()
            || !self.receiver_may_start()
            || !self.recovery_tab_is_current(run, tab_id, AdmissionPhase::Live)
        {
            return Step::Cleanup;
        }
        match self.recovery_owner_decision(&run.claimed) {
            RecoveryOwnerDecision::Current(_) => Step::Active(tab_id),
            RecoveryOwnerDecision::StoreUnavailable => {
                diag::note_edge(
                    &run.claimed.claim.job().id().to_string(),
                    "recovery-final-owner",
                    "store-unavailable",
                );
                Step::Deferred
            }
            RecoveryOwnerDecision::Lost => {
                diag::note("recovery-final-owner", "owner-lost");
                Step::Cleanup
            }
        }
    }

    fn starting_recovery_is_current(&self, run: &SpawnedRecoveryRun) -> bool {
        self.receiver_may_start()
            && run.authority.check(
                std::time::Instant::now(),
                self.receiver.is_enabled(),
                run.handle.generation,
                self.brain.receiver_destination_matches(
                    run.handle,
                    run.claimed.claim.job().id(),
                    AdmissionPhase::Starting,
                ),
            ) == PreparationGate::Authorized
    }

    pub(in crate::tui::app_brain::receiver) fn recovery_tab_is_current(
        &self,
        run: &SpawnedRecoveryRun,
        tab_id: SessionTabId,
        phase: AdmissionPhase,
    ) -> bool {
        let job = run.claimed.claim.job().id();
        run.handle.tab == BrainTab::Session(tab_id)
            && self
                .brain
                .admissions()
                .find_by_tab(run.handle.tab)
                .is_some_and(|entry| {
                    entry.handle == run.handle
                        && entry.kind == AdmissionKind::Receiver(job)
                        && entry.phase == phase
                })
            && self.brain.receiver_run_observations().iter().any(|tab| {
                tab.id == tab_id && tab.job_id == job && tab.instance == run.attribution.instance()
            })
    }

    fn confirm_recovery_launch(
        &self,
        run: &mut SpawnedRecoveryRun,
        observed_at_unix_ms: u64,
    ) -> Result<(), Step> {
        let observation = ReceiverLaunchObservation {
            token: run.claimed.claim.job().token(),
            instance: run.attribution.instance().to_owned(),
            session_id: run.attribution.registered_session().as_str().to_owned(),
            observed_at_unix_ms,
            authorized_at_unix_ms: observed_at_unix_ms,
        };
        match self.services.commit_receiver_recovery_job_launch(
            run.claimed.claim.job().id(),
            run.claimed.claim.claim().owner(),
            &observation,
        ) {
            Ok(true) => run.durable_launch_committed = true,
            Ok(false) => match self.services.receiver_recovery_launch_is_exact(
                run.claimed.claim.job().id(),
                run.claimed.claim.job().token(),
                &run.attribution,
            ) {
                Ok(true) => run.durable_launch_committed = true,
                Ok(false) => {
                    diag::note("recovery-activation", "launch-not-exact");
                    return Err(Step::Cleanup);
                }
                Err(error) => {
                    diag::failed("recovery-activation-exact", error.as_ref());
                    return Err(Step::Deferred);
                }
            },
            Err(error) => {
                crate::logging::log(format!(
                    "receiver recovery deferred boundary=launch-commit-store detail={}",
                    crate::logging::format_error_chain(error.as_ref())
                ));
                return Err(Step::Deferred);
            }
        }
        Ok(())
    }

    fn allocate_recovery(&mut self, run: &mut SpawnedRecoveryRun) -> bool {
        if !run.durable_launch_committed || !self.brain.receiver_run_observations().is_empty() {
            return false;
        }
        self.retire_unattached_receiver_admission(run.handle);
        #[cfg(test)]
        let reservation = self
            .receiver
            .take_recovery_tab_error()
            .map_or_else(|| self.brain.reserve_receiver_run(), Err);
        #[cfg(not(test))]
        let reservation = self.brain.reserve_receiver_run();
        let Ok(reservation) = reservation else {
            crate::logging::log("receiver recovery failed boundary=tab-allocation");
            return false;
        };
        let old_handles = self.brain.projected_handles();
        let job = run.claimed.claim.job();
        let title = receiver_tab_title(job.inbound().channel);
        let instance = run.attribution.instance().to_owned();
        let SpawnedRecoveryStage::PostSpawnOwner(controller) =
            std::mem::replace(&mut run.stage, SpawnedRecoveryStage::CleanupTabRemoved)
        else {
            unreachable!("only a detached recovery can allocate a tab")
        };
        let tab_id = self.brain.insert_reserved_receiver_run(
            &reservation,
            job.id(),
            title,
            instance,
            controller,
        );
        run.stage = SpawnedRecoveryStage::PostAllocationOwner(tab_id);
        run.handle = self
            .brain
            .admissions()
            .handle_for_tab(BrainTab::Session(tab_id))
            .expect("newly allocated receiver admission");
        self.reconcile_brain_after_change(&old_handles);
        #[cfg(test)]
        self.receiver
            .run_launch_boundary_hook(crate::tui::receiver::ReceiverLaunchBoundary::Allocation);
        true
    }
}
