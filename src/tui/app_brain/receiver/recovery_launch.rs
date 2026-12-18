//! Same-session launch of one durably claimed receiver recovery.

use std::sync::Arc;

use crate::agent::{AgentController, AgentSession, LaunchRequest, SessionScope};
use crate::state::{ReceiverRecoveryFailure, ReceiverRunClaim};
use crate::tui::App;
use crate::tui::receiver::{
    ClaimedReceiverRun, DurableReceiverRun, PreSpawnRecoveryOutcome, ReceiverSessionRegistration,
};

mod claim;
mod effects;
pub(super) mod pre_spawn_cleanup;

enum RecoveryOwnerDecision {
    Current(super::ownership::ReceiverOwnerObservation),
    Lost,
    StoreUnavailable,
}

impl App {
    pub(super) fn launch_claimed_receiver_recovery(&mut self, claimed: ClaimedReceiverRun) {
        let preparation_authority =
            super::preparation::PreparationAuthority::begin(1, std::time::Instant::now());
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
            super::diag::note("recovery-launch", "preparation-budget-expired");
            return;
        };
        let cancel = crate::agent::CancelToken::new();
        let probe_session = session;
        let pending = crate::agent::PendingLaunch::spawn(
            1,
            cancel.clone(),
            move |worker_cancel| {
                let availability = controller.ensure_available_with(budget, &worker_cancel);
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

    pub(super) fn poll_probing_recovery_run(
        &mut self,
        mut probe: crate::tui::receiver::ProbingRecoveryRun,
        receiver_enabled: bool,
    ) {
        let gate = probe
            .authority
            .check(std::time::Instant::now(), receiver_enabled, 1, true);
        if gate != super::preparation::PreparationGate::Authorized {
            probe.pending.cancel();
            return;
        }
        let Some(outcome) = probe.pending.try_poll() else {
            self.receiver
                .store_durable_run(DurableReceiverRun::RecoveryProbing(probe));
            return;
        };
        let (controller, availability, probed_resume) = match outcome {
            Ok(crate::tui::receiver::ProbedReceiverController {
                controller,
                availability,
                resume_exists,
            }) => (controller, availability, resume_exists),
            Err(error) => {
                crate::logging::log(format!("receiver recovery probe worker failed: {error}"));
                self.fail_receiver_recovery_attempt(
                    &probe.claimed.claim,
                    ReceiverRecoveryFailure::Planning,
                );
                return;
            }
        };
        let claimed = probe.claimed;
        let kind = probe.kind;
        let capability_plan = probe.capability_plan;
        let preparation_authority = probe.authority;
        let budget = probe.budget;
        let cancel = probe.cancel;
        let actor = claimed.claim.job().inbound().actor.clone();
        let Some(binding) = claimed.claim.conversation().binding() else {
            super::diag::note("recovery-launch", "no-binding");
            self.fail_receiver_recovery_resume(&claimed.claim);
            return;
        };
        let Ok(session) = AgentSession::new(binding.native_session_id()) else {
            super::diag::note("recovery-launch", "invalid-binding");
            self.fail_receiver_recovery_resume(&claimed.claim);
            return;
        };
        #[cfg(test)]
        self.receiver.run_launch_boundary_hook(
            crate::tui::receiver::ReceiverLaunchBoundary::AvailabilityProbe,
        );
        match self.recovery_owner_decision(&claimed) {
            RecoveryOwnerDecision::Current(_) => {}
            RecoveryOwnerDecision::Lost => {
                pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                    &mut self.receiver,
                    &self.services,
                    claimed,
                    controller,
                    None,
                    PreSpawnRecoveryOutcome::Lost,
                );
                return;
            }
            RecoveryOwnerDecision::StoreUnavailable => {
                pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                    &mut self.receiver,
                    &self.services,
                    claimed,
                    controller,
                    None,
                    PreSpawnRecoveryOutcome::RestoreClaim,
                );
                return;
            }
        }
        if availability.is_err() {
            crate::logging::log("receiver recovery failed boundary=frontend-availability");
            pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                &mut self.receiver,
                &self.services,
                claimed,
                controller,
                None,
                PreSpawnRecoveryOutcome::Failure(ReceiverRecoveryFailure::Planning),
            );
            return;
        }

        let validation = probed_resume.unwrap_or(Ok(false));
        #[cfg(test)]
        self.receiver.run_launch_boundary_hook(
            crate::tui::receiver::ReceiverLaunchBoundary::ResumeValidation,
        );
        match self.recovery_owner_decision(&claimed) {
            RecoveryOwnerDecision::Current(_) => {}
            RecoveryOwnerDecision::Lost => {
                pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                    &mut self.receiver,
                    &self.services,
                    claimed,
                    controller,
                    None,
                    PreSpawnRecoveryOutcome::Lost,
                );
                return;
            }
            RecoveryOwnerDecision::StoreUnavailable => {
                pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                    &mut self.receiver,
                    &self.services,
                    claimed,
                    controller,
                    None,
                    PreSpawnRecoveryOutcome::RestoreClaim,
                );
                return;
            }
        }
        match validation {
            Ok(true) => {}
            Ok(false) => {
                super::diag::note("recovery-launch", "resume-candidate-missing");
                pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                    &mut self.receiver,
                    &self.services,
                    claimed,
                    controller,
                    None,
                    PreSpawnRecoveryOutcome::ResumeUnavailable,
                );
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver recovery failed boundary=resume-validation detail={error}"
                ));
                pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                    &mut self.receiver,
                    &self.services,
                    claimed,
                    controller,
                    None,
                    PreSpawnRecoveryOutcome::ResumeUnavailable,
                );
                return;
            }
        }

        let pid = i32::try_from(std::process::id()).unwrap_or(0);
        let scope = SessionScope::new(kind, self.context.workspace().id(), actor.clone());
        let spawned = {
            let registration_result = ReceiverSessionRegistration::claim_resume(
                &self.services,
                claimed.claim.job().conversation_id(),
                &claimed.identity,
                &session,
                pid,
                &scope,
            );
            #[cfg(test)]
            self.receiver.run_launch_boundary_hook(
                crate::tui::receiver::ReceiverLaunchBoundary::Registration,
            );
            let registration = match (self.recovery_owner_decision(&claimed), registration_result) {
                (RecoveryOwnerDecision::Current(_), Ok(Some(registration))) => registration,
                (RecoveryOwnerDecision::Lost, result) => {
                    let attribution = result
                        .ok()
                        .flatten()
                        .map(ReceiverSessionRegistration::commit);
                    pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                        &mut self.receiver,
                        &self.services,
                        claimed,
                        controller,
                        attribution,
                        PreSpawnRecoveryOutcome::Lost,
                    );
                    return;
                }
                (RecoveryOwnerDecision::StoreUnavailable, result) => {
                    let attribution = result
                        .ok()
                        .flatten()
                        .map(ReceiverSessionRegistration::commit);
                    pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                        &mut self.receiver,
                        &self.services,
                        claimed,
                        controller,
                        attribution,
                        PreSpawnRecoveryOutcome::RestoreClaim,
                    );
                    return;
                }
                (RecoveryOwnerDecision::Current(_), Ok(None)) => {
                    super::diag::note("recovery-launch", "registration-miss");
                    pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                        &mut self.receiver,
                        &self.services,
                        claimed,
                        controller,
                        None,
                        PreSpawnRecoveryOutcome::Failure(ReceiverRecoveryFailure::Registration),
                    );
                    return;
                }
                (RecoveryOwnerDecision::Current(_), Err(error)) => {
                    crate::logging::log(format!(
                        "receiver recovery failed boundary=session-registration detail={}",
                        crate::logging::format_error_chain(error.as_ref())
                    ));
                    pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                        &mut self.receiver,
                        &self.services,
                        claimed,
                        controller,
                        None,
                        PreSpawnRecoveryOutcome::Failure(ReceiverRecoveryFailure::Registration),
                    );
                    return;
                }
            };

            let plan = crate::tui::receiver::planning::plan_receiver_recovery(
                claimed.claim.job().id(),
                claimed.claim.job().token(),
                session,
            );
            #[cfg(test)]
            self.receiver.run_launch_boundary_hook(
                crate::tui::receiver::ReceiverLaunchBoundary::RecoveryPreLaunchAuthorization,
            );
            let owner = match self.authorize_receiver_owner_now(&claimed.claim) {
                Ok(Some(owner)) if self.receiver.is_enabled() => owner,
                Ok(Some(_)) => {
                    let attribution = registration.commit();
                    pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                        &mut self.receiver,
                        &self.services,
                        claimed,
                        controller,
                        Some(attribution),
                        PreSpawnRecoveryOutcome::RestoreClaim,
                    );
                    return;
                }
                Ok(None) => {
                    let attribution = registration.commit();
                    pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                        &mut self.receiver,
                        &self.services,
                        claimed,
                        controller,
                        Some(attribution),
                        PreSpawnRecoveryOutcome::Lost,
                    );
                    return;
                }
                Err(_) => {
                    crate::logging::log(
                        "receiver recovery deferred boundary=pre-launch-owner-store",
                    );
                    let attribution = registration.commit();
                    pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                        &mut self.receiver,
                        &self.services,
                        claimed,
                        controller,
                        Some(attribution),
                        PreSpawnRecoveryOutcome::RestoreClaim,
                    );
                    return;
                }
            };
            #[cfg(test)]
            self.receiver.run_launch_boundary_hook(
                crate::tui::receiver::ReceiverLaunchBoundary::RecoveryLaunchPreparation,
            );
            match self.services.prepare_receiver_recovery_launch(
                claimed.claim.job().id(),
                claimed.claim.claim().owner(),
                owner.observed_at_unix_ms(),
            ) {
                Ok(true) => {}
                Ok(false) => {
                    super::diag::note("recovery-launch", "prepare-miss");
                    let attribution = registration.commit();
                    pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                        &mut self.receiver,
                        &self.services,
                        claimed,
                        controller,
                        Some(attribution),
                        PreSpawnRecoveryOutcome::Lost,
                    );
                    return;
                }
                Err(error) => {
                    crate::logging::log(format!(
                        "receiver recovery failed boundary=launch-preparation-store detail={}",
                        crate::logging::format_error_chain(error.as_ref())
                    ));
                    let attribution = registration.commit();
                    pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                        &mut self.receiver,
                        &self.services,
                        claimed,
                        controller,
                        Some(attribution),
                        PreSpawnRecoveryOutcome::RestoreClaim,
                    );
                    return;
                }
            }

            let hooks = self.receiver_hook_metadata(&claimed, pid);
            let mut request = LaunchRequest::from_trusted_context(
                Arc::clone(&self.context.command().workspace),
                actor,
                plan.session_plan().clone(),
                Some(plan.initial_prompt().to_owned()),
                self.context.access_mode(),
            );
            if let Some(capability_plan) = capability_plan {
                request = request.with_capability_plan(capability_plan);
            }
            if std::time::Instant::now() >= budget.effective_end() || cancel.is_cancelled() {
                let attribution = registration.commit();
                pre_spawn_cleanup::begin_recovery_pre_spawn_cleanup(
                    &mut self.receiver,
                    &self.services,
                    claimed,
                    controller,
                    Some(attribution),
                    PreSpawnRecoveryOutcome::Lost,
                );
                return;
            }
            request = request.with_hook_metadata(hooks);
            let attribution = registration.commit();
            let pending = crate::agent::PendingLaunch::spawn(
                1,
                cancel,
                move |worker_cancel| {
                    let bounded_request = request.with_preparation_controls(budget, worker_cancel);
                    let prepared = controller.prepare_launch(&bounded_request)?;
                    Ok(crate::tui::receiver::PreparedReceiverController {
                        controller,
                        prepared,
                    })
                },
            );
            self.receiver
                .store_durable_run(DurableReceiverRun::RecoveryPreparing(
                    crate::tui::receiver::PreparingRecoveryRun {
                        claimed,
                        attribution,
                        pid,
                        authority: preparation_authority,
                        pending,
                    },
                ));
            None
        };
        if let Some(spawned) = spawned {
            self.continue_spawned_receiver_recovery(spawned);
        }
        #[cfg(test)]
        if self.brain.deterministic_pending_drain() {
            self.drain_preparing_receiver_for_test();
        }
    }

    pub(super) fn poll_preparing_recovery_run(
        &mut self,
        mut prep: crate::tui::receiver::PreparingRecoveryRun,
        receiver_enabled: bool,
    ) {
        let gate = prep
            .authority
            .check(std::time::Instant::now(), receiver_enabled, 1, true);
        if gate != super::preparation::PreparationGate::Authorized {
            prep.pending.cancel();
            let _ = self.services.release_receiver_session(&prep.attribution);
            return;
        }
        match self.recovery_owner_decision(&prep.claimed) {
            RecoveryOwnerDecision::Current(_) => {}
            RecoveryOwnerDecision::Lost => {
                prep.pending.cancel();
                let _ = self.services.release_receiver_session(&prep.attribution);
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
        if let Some(spawned) = spawned {
            self.continue_spawned_receiver_recovery(spawned);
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
