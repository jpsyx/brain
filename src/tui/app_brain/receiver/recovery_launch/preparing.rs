//! Asynchronous preparation polling for durably claimed receiver recovery runs.

use crate::state::ReceiverRecoveryFailure;
use crate::tui::App;
use crate::tui::receiver::{DurableReceiverRun, ReceiverSessionRegistration};

use super::RecoveryOwnerDecision;

impl App {
    pub(in crate::tui::app_brain::receiver) fn poll_preparing_recovery_run(
        &mut self,
        mut prep: crate::tui::receiver::PreparingRecoveryRun,
        receiver_enabled: bool,
    ) {
        if receiver_enabled && !self.receiver_may_start() {
            self.hold_receiver_launch(&prep.claimed);
            self.receiver
                .store_durable_run(DurableReceiverRun::RecoveryPreparing(prep));
            return;
        }
        let handle = prep.handle;
        let current = self.brain.receiver_destination_matches(
            handle,
            prep.claimed.claim.job().id(),
            crate::tui::state::AdmissionPhase::Starting,
        );
        let gate = prep.authority.check(
            std::time::Instant::now(),
            receiver_enabled,
            handle.generation,
            current,
        );
        if gate != super::super::preparation::PreparationGate::Authorized {
            if gate == super::super::preparation::PreparationGate::PreparationBudgetExpired {
                self.release_receiver_launch(&prep.claimed);
            }
            prep.pending.cancel();
            let _ = self.services.release_receiver_session(&prep.attribution);
            if current {
                self.retire_unattached_receiver_admission(handle);
            }
            return;
        }
        match self.recovery_owner_decision(&prep.claimed) {
            RecoveryOwnerDecision::Current(_) => {}
            RecoveryOwnerDecision::Lost => {
                prep.pending.cancel();
                let _ = self.services.release_receiver_session(&prep.attribution);
                self.retire_unattached_receiver_admission(handle);
                return;
            }
            RecoveryOwnerDecision::StoreUnavailable => {
                self.receiver
                    .store_durable_run(DurableReceiverRun::RecoveryPreparing(prep));
                return;
            }
        }
        let Some(outcome) = prep.pending.try_poll() else {
            self.receiver
                .store_durable_run(DurableReceiverRun::RecoveryPreparing(prep));
            return;
        };
        if let Ok(crate::tui::receiver::PreparedReceiverController {
            controller,
            prepared,
        }) = outcome
        {
            let (spawn, _binding) = issue_recovery_spawn(controller, prepared);
            self.receiver
                .store_durable_run(DurableReceiverRun::RecoveryIssued(
                    crate::tui::receiver::IssuedRecoveryRun {
                        handle,
                        claimed: prep.claimed,
                        attribution: prep.attribution,
                        pid: prep.pid,
                        authority: prep.authority,
                        spawn,
                        canceled: false,
                        cleanup_authority:
                            crate::tui::receiver::ReceiverCleanupAuthority::Unresolved,
                        answer_won: false,
                    },
                ));
        } else {
            crate::logging::log("receiver recovery failed boundary=async-preparation");
            let registration =
                ReceiverSessionRegistration::from_committed(&self.services, prep.attribution);
            let _ = registration.cleanup();
            self.fail_receiver_recovery_attempt(
                &prep.claimed.claim,
                ReceiverRecoveryFailure::Spawn,
            );
            self.retire_unattached_receiver_admission(handle);
        }
    }
}

fn issue_recovery_spawn(
    controller: crate::agent::AgentController,
    prepared: crate::agent::PreparedLaunch,
) -> (crate::agent::IssuedSpawn, crate::agent::IssuedBinding) {
    controller.issue_spawn(prepared)
}
