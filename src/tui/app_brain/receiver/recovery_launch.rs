//! Same-session launch of one durably claimed receiver recovery.

use crate::agent::{AgentController, AgentSession};
use crate::state::{ReceiverRecoveryFailure, ReceiverRunClaim};
use crate::tui::App;
use crate::tui::receiver::{ClaimedReceiverRun, DurableReceiverRun};

mod claim;
mod effects;
pub(super) mod pre_spawn_cleanup;

mod preparing;
mod probing;
enum RecoveryOwnerDecision {
    Current(super::ownership::ReceiverOwnerObservation),
    Lost,
    StoreUnavailable,
}

impl App {
    pub(super) fn launch_claimed_receiver_recovery(&mut self, claimed: ClaimedReceiverRun) {
        let preparation_started = std::time::Instant::now();
        let Some(binding) = claimed.claim.conversation().binding() else {
            super::diag::note("recovery-launch", "no-binding");
            self.fail_receiver_recovery_resume(&claimed.claim);
            return;
        };
        let kind = binding.frontend();
        let Ok(session) = AgentSession::new(binding.native_session_id()) else {
            super::diag::note("recovery-launch", "invalid-binding");
            self.fail_receiver_recovery_resume(&claimed.claim);
            return;
        };
        let Ok(capability_plan) = self.launch_capability_plan() else {
            crate::logging::log("receiver recovery failed boundary=capability-planning");
            self.fail_receiver_recovery_attempt(&claimed.claim, ReceiverRecoveryFailure::Planning);
            return;
        };
        #[cfg(test)]
        self.receiver.run_launch_boundary_hook(
            crate::tui::receiver::ReceiverLaunchBoundary::CapabilityPlanning,
        );

        match self.recovery_owner_decision(&claimed) {
            RecoveryOwnerDecision::Current(_) => {}
            RecoveryOwnerDecision::Lost => return,
            RecoveryOwnerDecision::StoreUnavailable => {
                self.receiver
                    .store_durable_run(DurableReceiverRun::RecoveryClaimed(claimed));
                return;
            }
        }
        let handle = match self.admit_receiver_attempt(
            claimed.claim.job().id(),
            claimed.claim.job().inbound().channel,
        ) {
            Ok(handle) => handle,
            Err(error) => {
                crate::logging::log(format!("receiver recovery probe admission failed: {error}"));
                self.fail_receiver_recovery_attempt(
                    &claimed.claim,
                    ReceiverRecoveryFailure::Planning,
                );
                return;
            }
        };
        let preparation_authority =
            super::preparation::PreparationAuthority::begin(handle.generation, preparation_started);
        let actor = claimed.claim.job().inbound().actor.clone();
        let configured_command = crate::agent::configured_command(self.context.command(), kind);
        let transport = super::launch::receiver_transport(self);
        let controller = AgentController::configured_with_command(
            self.context.command(),
            kind,
            configured_command,
            actor,
            transport,
        );
        let now = std::time::Instant::now();
        let Some(budget) = crate::agent::Budget::for_duration(
            now,
            preparation_authority.remaining(now),
        ) else {
            self.retire_unattached_receiver_admission(handle);
            super::diag::note("recovery-launch", "preparation-budget-expired");
            return;
        };
        let cancel = crate::agent::CancelToken::new();
        let probe_session = session;
        let pending = crate::agent::PendingLaunch::spawn(
            handle.generation,
            cancel.clone(),
            move |worker_cancel| {
                let availability = controller.ensure_available_for_mode_with(
                    crate::agent::LaunchMode::PromptedResume,
                    budget,
                    &worker_cancel,
                );
                let resume_exists = if availability.is_ok() {
                    Some(controller.resume_candidate_exists_with(
                        &probe_session,
                        budget,
                        &worker_cancel,
                    ))
                } else {
                    None
                };
                Ok(crate::tui::receiver::ProbedReceiverController {
                    controller,
                    availability,
                    resume_exists,
                })
            },
        );
        self.receiver
            .store_durable_run(DurableReceiverRun::RecoveryProbing(
                crate::tui::receiver::ProbingRecoveryRun {
                    handle,
                    claimed,
                    kind,
                    capability_plan,
                    authority: preparation_authority,
                    budget,
                    cancel,
                    pending,
                },
            ));
        #[cfg(test)]
        if self.brain.deterministic_pending_drain() {
            self.drain_preparing_receiver_for_test();
        }
    }


    fn recovery_owner_decision(&self, claimed: &ClaimedReceiverRun) -> RecoveryOwnerDecision {
        match self.authorize_receiver_owner_now(&claimed.claim) {
            Ok(Some(owner)) => RecoveryOwnerDecision::Current(owner),
            Ok(None) => RecoveryOwnerDecision::Lost,
            Err(error) => {
                crate::logging::log(format!(
                    "receiver recovery deferred boundary=owner-store detail={}",
                    crate::logging::format_error_chain(error.as_ref())
                ));
                RecoveryOwnerDecision::StoreUnavailable
            }
        }
    }

    fn fail_receiver_recovery_resume(&self, claim: &ReceiverRunClaim) {
        let now = self.receiver_now_unix_ms();
        if self
            .services
            .fail_receiver_recovery_resume(claim.job().id(), claim.claim().owner(), now)
            .is_err()
        {
            crate::logging::log("receiver recovery failed boundary=resume-failure-store");
        }
    }

    fn fail_receiver_recovery_attempt(
        &self,
        claim: &ReceiverRunClaim,
        failure: ReceiverRecoveryFailure,
    ) {
        let now = self.receiver_now_unix_ms();
        if self
            .services
            .fail_receiver_recovery_attempt(claim.job().id(), claim.claim().owner(), now, failure)
            .is_err()
        {
            crate::logging::log("receiver recovery failed boundary=launch-failure-store");
        }
    }
}

pub(super) fn shutdown_failure_or(
    cleanup: &anyhow::Result<()>,
    otherwise: ReceiverRecoveryFailure,
) -> ReceiverRecoveryFailure {
    if cleanup.is_err() {
        ReceiverRecoveryFailure::Shutdown
    } else {
        otherwise
    }
}
