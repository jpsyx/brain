//! Asynchronous preparation polling for durably claimed receiver recovery runs.

use crate::state::ReceiverRecoveryFailure;
use crate::tui::App;
use crate::tui::receiver::{DurableReceiverRun, ReceiverSessionRegistration};

use super::{RecoveryOwnerDecision, effects};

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
        let gate = prep.authority.check(
            std::time::Instant::now(),
            receiver_enabled,
            handle.generation,
            self.receiver_admission_matches(handle),
        );
        if gate != super::super::preparation::PreparationGate::Authorized {
            if gate == super::super::preparation::PreparationGate::PreparationBudgetExpired {
                self.release_receiver_launch(&prep.claimed);
            }
            prep.pending.cancel();
            let _ = self.services.release_receiver_session(&prep.attribution);
            self.retire_unattached_receiver_admission(handle);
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
        let spawned = {
            let registration =
                ReceiverSessionRegistration::from_committed(&self.services, prep.attribution);
            if let Ok(crate::tui::receiver::PreparedReceiverController {
                controller,
                prepared,
            }) = outcome
            {
                effects::spawn_prepared_claimed_receiver_recovery(
                    &self.services,
                    prep.claimed,
                    registration,
                    controller,
                    prepared,
                    prep.pid,
                    || {
                        #[cfg(test)]
                        self.receiver.run_launch_boundary_hook(
                            crate::tui::receiver::ReceiverLaunchBoundary::Spawn,
                        );
                    },
                )
            } else {
                crate::logging::log("receiver recovery failed boundary=async-preparation");
                let _ = registration.cleanup();
                self.fail_receiver_recovery_attempt(
                    &prep.claimed.claim,
                    ReceiverRecoveryFailure::Spawn,
                );
                None
            }
        };
        // Release the probe-entry Starting admission before recovery activation
        // (which reserves and inserts its own receiver tab) or on prep failure.
        self.retire_unattached_receiver_admission(handle);
        if let Some(spawned) = spawned {
            self.continue_spawned_receiver_recovery(spawned);
        }
    }
}
