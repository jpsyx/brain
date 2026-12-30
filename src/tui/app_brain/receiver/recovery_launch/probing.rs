//! Asynchronous resume probing for durably claimed receiver recovery runs.

use std::sync::Arc;

use crate::agent::{AgentSession, LaunchRequest, SessionScope};
use crate::state::ReceiverRecoveryFailure;
use crate::tui::App;
use crate::tui::receiver::{
    DurableReceiverRun, PreSpawnRecoveryOutcome, ReceiverSessionRegistration,
};

use super::{RecoveryOwnerDecision, pre_spawn_cleanup};

impl App {
    pub(in crate::tui::app_brain::receiver) fn poll_probing_recovery_run(
        &mut self,
        mut probe: crate::tui::receiver::ProbingRecoveryRun,
        receiver_enabled: bool,
    ) {
        if receiver_enabled && !self.receiver_may_start() {
            self.hold_receiver_launch(&probe.claimed);
            self.receiver
                .store_durable_run(DurableReceiverRun::RecoveryProbing(probe));
            return;
        }
        let handle = probe.handle;
        let gate = probe.authority.check(
            std::time::Instant::now(),
            receiver_enabled,
            handle.generation,
            self.receiver_admission_matches(handle),
        );
        if gate != super::super::preparation::PreparationGate::Authorized {
            if gate == super::super::preparation::PreparationGate::PreparationBudgetExpired {
                self.release_receiver_launch(&probe.claimed);
            }
            probe.pending.cancel();
            self.retire_unattached_receiver_admission(handle);
            return;
        }
        let Some(outcome) = probe.pending.try_poll() else {
            self.receiver
                .store_durable_run(DurableReceiverRun::RecoveryProbing(probe));
            return;
        };
        self.finish_probing_recovery_run(probe, outcome);
        if !self.receiver.durable_run_kind_is_preparing() {
            self.retire_unattached_receiver_admission(handle);
        }
    }

    fn finish_probing_recovery_run(
        &mut self,
        probe: crate::tui::receiver::ProbingRecoveryRun,
        outcome: Result<crate::tui::receiver::ProbedReceiverController, crate::agent::AgentError>,
    ) {
        let handle = probe.handle;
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
            super::super::diag::note("recovery-launch", "no-binding");
            self.fail_receiver_recovery_resume(&claimed.claim);
            return;
        };
        let Ok(session) = AgentSession::new(binding.native_session_id()) else {
            super::super::diag::note("recovery-launch", "invalid-binding");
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
                super::super::diag::note("recovery-launch", "resume-candidate-missing");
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
                    super::super::diag::note("recovery-launch", "registration-miss");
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
                    super::super::diag::note("recovery-launch", "prepare-miss");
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
            let (role, title) = super::super::launch::receiver_role(actor.channel());
            let mut request = LaunchRequest::from_trusted_context(
                Arc::clone(&self.context.command().workspace),
                actor,
                plan.session_plan().clone(),
                Some(plan.initial_prompt().to_owned()),
                self.context.access_mode(),
            )
            .with_session_role(role, title);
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
                handle.generation,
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
                        handle,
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
}
