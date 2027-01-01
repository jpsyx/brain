//! Asynchronous resume probing and preparation handoff for claimed receiver runs.

use std::sync::Arc;

use super::cleanup_unregistered;
use crate::agent::LaunchRequest;
use crate::state::ReceiverLaunchFailure;
use crate::tui::App;
use crate::tui::receiver::{DurableReceiverRun, ReceiverSessionRegistration};

impl App {
    pub(in crate::tui::app_brain::receiver) fn poll_probing_receiver_run(
        &mut self,
        mut probe: crate::tui::receiver::ProbingReceiverRun,
        receiver_enabled: bool,
    ) {
        if receiver_enabled && !self.receiver_may_start() {
            self.hold_receiver_launch(&probe.claimed);
            self.receiver
                .store_durable_run(DurableReceiverRun::Probing(probe));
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
            let cat = crate::agent::classify_stage_failure(
                crate::agent::LaunchFailureStage::AuthorityLost,
            );
            crate::logging::log(format!(
                "receiver async probe aborted category={} gate={gate:?}",
                cat.code()
            ));
            probe.pending.cancel();
            self.retire_unattached_receiver_admission(handle);
            return;
        }
        let Some(outcome) = probe.pending.try_poll() else {
            self.receiver
                .store_durable_run(DurableReceiverRun::Probing(probe));
            return;
        };
        self.finish_probing_receiver_run(probe, outcome);
        if !self.receiver.durable_run_kind_is_preparing() {
            self.retire_unattached_receiver_admission(handle);
        }
    }

    fn finish_probing_receiver_run(
        &mut self,
        probe: crate::tui::receiver::ProbingReceiverRun,
        outcome: Result<crate::tui::receiver::ProbedReceiverController, crate::agent::AgentError>,
    ) {
        let handle = probe.handle;
        // Probing has not prepared or spawned this controller, so an early
        // interactive stop owns no lease and cannot defer for record contention.
        let (mut controller, availability, probed_resume) = match outcome {
            Ok(crate::tui::receiver::ProbedReceiverController {
                controller,
                availability,
                resume_exists,
            }) => (controller, availability, resume_exists),
            Err(error) => {
                crate::logging::log(format!("receiver probe worker failed: {error}"));
                self.retire_unattached_receiver_admission(handle);
                if let Err(retry_error) = self
                    .retry_receiver_owner_now(&probe.claimed.claim, ReceiverLaunchFailure::Planning)
                {
                    super::super::diag::failed("launch-retry", retry_error.as_ref());
                }
                return;
            }
        };
        #[cfg(test)]
        let probed_resume = self
            .receiver
            .take_resume_probe_error()
            .map_or(probed_resume, |error| Some(Err(error)));
        let claimed = probe.claimed;
        let staged_attachments = probe.staged_attachments;
        let local_attachment_paths = staged_attachments
            .staged()
            .iter()
            .filter_map(|attachment| attachment.path.as_deref())
            .collect::<Vec<_>>();
        let capability_plan = probe.capability_plan;
        let preparation_authority = probe.authority;
        let budget = probe.budget;
        let cancel = probe.cancel;
        let actor = claimed.claim.job().inbound().actor.clone();
        #[cfg(test)]
        self.receiver.run_launch_boundary_hook(
            crate::tui::receiver::ReceiverLaunchBoundary::AvailabilityProbe,
        );
        match self.authorize_receiver_owner_now(&claimed.claim) {
            Ok(Some(_)) => {
                let gate = preparation_authority.check(
                    std::time::Instant::now(),
                    true,
                    handle.generation,
                    self.receiver_admission_matches(handle),
                );
                if gate != super::super::preparation::PreparationGate::Authorized {
                    let cat = crate::agent::classify_stage_failure(
                        crate::agent::LaunchFailureStage::AuthorityLost,
                    );
                    crate::logging::log(format!(
                        "receiver preparation authority lost category={}",
                        cat.code()
                    ));
                    super::super::diag::note("launch", "preparation-budget-expired");
                    self.retire_unattached_receiver_admission(handle);
                    return;
                }
            }
            Ok(None) => {
                super::super::diag::note("launch", "owner-lost-availability");
                cleanup_unregistered(&mut controller);
                self.retire_unattached_receiver_admission(handle);
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver post-availability claim validation failed: {error:#}"
                ));
                cleanup_unregistered(&mut controller);
                self.retire_unattached_receiver_admission(handle);
                self.receiver
                    .store_durable_run(DurableReceiverRun::Claimed(claimed));
                return;
            }
        }
        if let Err(error) = availability {
            crate::logging::log(format!("receiver frontend unavailable: {error}"));
            cleanup_unregistered(&mut controller);
            self.retire_unattached_receiver_admission(handle);
            if let Err(error) =
                self.retry_receiver_owner_now(&claimed.claim, ReceiverLaunchFailure::Planning)
            {
                super::super::diag::failed("launch-retry", error.as_ref());
            }
            return;
        }

        let pid = i32::try_from(std::process::id()).unwrap_or(0);
        let scope = crate::agent::SessionScope::new(
            self.context.agent_kind(),
            self.context.workspace().id(),
            actor.clone(),
        );
        #[cfg(test)]
        let receiver = &mut self.receiver;
        let resume = super::super::resume::decide_with_probe_result(
            &controller,
            &self.services,
            &claimed,
            pid,
            &scope,
            probed_resume,
            |boundary| {
                #[cfg(test)]
                receiver.run_launch_boundary_hook(match boundary {
                    super::super::resume::ReceiverResumeBoundary::Validation => {
                        crate::tui::receiver::ReceiverLaunchBoundary::ResumeValidation
                    }
                    super::super::resume::ReceiverResumeBoundary::Registration => {
                        crate::tui::receiver::ReceiverLaunchBoundary::Registration
                    }
                });
                #[cfg(not(test))]
                let _ = boundary;
            },
        );
        let (resume_session, resume_registration) = match resume {
            super::super::resume::ReceiverResumeDecision::Fresh => (None, None),
            super::super::resume::ReceiverResumeDecision::Registered {
                session,
                registration,
            } => (Some(session), Some(registration)),
            super::super::resume::ReceiverResumeDecision::Lost => {
                super::super::diag::note("launch", "resume-owner-lost");
                cleanup_unregistered(&mut controller);
                return;
            }
            super::super::resume::ReceiverResumeDecision::Deferred => {
                cleanup_unregistered(&mut controller);
                self.receiver
                    .store_durable_run(DurableReceiverRun::Claimed(claimed));
                return;
            }
            super::super::resume::ReceiverResumeDecision::ValidationFailed => {
                cleanup_unregistered(&mut controller);
                if let Err(error) = self
                    .retry_receiver_owner_now(&claimed.claim, ReceiverLaunchFailure::Planning)
                {
                    super::super::diag::failed("launch-retry", error.as_ref());
                }
                return;
            }
            super::super::resume::ReceiverResumeDecision::RegistrationFailed => {
                cleanup_unregistered(&mut controller);
                if let Err(error) = self
                    .retry_receiver_owner_now(&claimed.claim, ReceiverLaunchFailure::Registration)
                {
                    super::super::diag::failed("launch-retry", error.as_ref());
                }
                return;
            }
        };
        let Some(plan) = crate::tui::receiver::planning::plan_receiver_launch(
            claimed.claim.job(),
            claimed.claim.conversation(),
            &local_attachment_paths,
            crate::agent::AgentSession::new(uuid::Uuid::new_v4().to_string())
                .expect("a fresh native session UUID is non-blank"),
            resume_session,
        ) else {
            super::super::diag::note("launch", "planning-failed");
            if let Some(registration) = resume_registration {
                if let Err(error) = registration.cleanup() {
                    super::super::diag::failed("launch-cleanup", error.as_ref());
                }
            }
            cleanup_unregistered(&mut controller);
            if let Err(error) =
                self.retry_receiver_owner_now(&claimed.claim, ReceiverLaunchFailure::Planning)
            {
                super::super::diag::failed("launch-retry", error.as_ref());
            }
            return;
        };

        let registration = if let Some(registration) = resume_registration {
            registration
        } else {
            let registration = ReceiverSessionRegistration::register_fresh(
                &self.services,
                claimed.claim.job().conversation_id(),
                &claimed.identity,
                pid,
                &scope,
            );
            #[cfg(test)]
            self.receiver.run_launch_boundary_hook(
                crate::tui::receiver::ReceiverLaunchBoundary::Registration,
            );
            match self.authorize_receiver_owner_now(&claimed.claim) {
                Ok(Some(_)) => {}
                Ok(None) => {
                    super::super::diag::note("launch", "owner-lost-registration");
                    cleanup_unregistered(&mut controller);
                    return;
                }
                Err(error) => {
                    crate::logging::log(format!(
                        "receiver post-registration claim validation failed: {error:#}"
                    ));
                    cleanup_unregistered(&mut controller);
                    self.receiver
                        .store_durable_run(DurableReceiverRun::Claimed(claimed));
                    return;
                }
            }
            match registration {
                Ok(registration) => registration,
                Err(error) => {
                    crate::logging::log(format!("receiver session registration failed: {error:#}"));
                    cleanup_unregistered(&mut controller);
                    if let Err(error) = self.retry_receiver_owner_now(
                        &claimed.claim,
                        ReceiverLaunchFailure::Registration,
                    ) {
                        super::super::diag::failed("launch-retry", error.as_ref());
                    }
                    return;
                }
            }
        };

        let owner = match self.authorize_receiver_owner_now(&claimed.claim) {
            Ok(Some(owner)) if self.receiver.is_enabled() => owner,
            Ok(Some(_)) => {
                if let Err(error) = registration.cleanup() {
                    super::super::diag::failed("launch-cleanup", error.as_ref());
                }
                if let Err(error) = controller.shutdown_interactive() {
                    super::super::diag::failed("launch-shutdown", &error);
                }
                self.receiver
                    .store_durable_run(DurableReceiverRun::Claimed(claimed));
                return;
            }
            Ok(None) => {
                if let Err(error) = registration.cleanup() {
                    super::super::diag::failed("launch-cleanup", error.as_ref());
                }
                if let Err(error) = controller.shutdown_interactive() {
                    super::super::diag::failed("launch-shutdown", &error);
                }
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver pre-launch claim validation failed: {error:#}"
                ));
                if let Err(error) = registration.cleanup() {
                    super::super::diag::failed("launch-cleanup", error.as_ref());
                }
                if let Err(error) = controller.shutdown_interactive() {
                    super::super::diag::failed("launch-shutdown", &error);
                }
                self.receiver
                    .store_durable_run(DurableReceiverRun::Claimed(claimed));
                return;
            }
        };
        match self.services.prepare_receiver_launch(
            claimed.claim.job().id(),
            claimed.claim.claim().owner(),
            owner.observed_at_unix_ms(),
        ) {
            Ok(true) => {}
            Ok(false) => {
                if let Err(error) = registration.cleanup() {
                    super::super::diag::failed("launch-cleanup", error.as_ref());
                }
                if let Err(error) = controller.shutdown_interactive() {
                    super::super::diag::failed("launch-shutdown", &error);
                }
                return;
            }
            Err(error) => {
                crate::logging::log(format!("receiver launch preparation failed: {error:#}"));
                if let Err(error) = registration.cleanup() {
                    super::super::diag::failed("launch-cleanup", error.as_ref());
                }
                if let Err(error) = controller.shutdown_interactive() {
                    super::super::diag::failed("launch-shutdown", &error);
                }
                return;
            }
        }

        let hooks = self.receiver_hook_metadata(&claimed, pid);
        let (role, title) = super::receiver_role(actor.channel());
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
            let cat = crate::agent::classify_stage_failure(
                crate::agent::LaunchFailureStage::AuthorityLost,
            );
            crate::logging::log(format!(
                "receiver preparation budget exhausted before spawn category={}",
                cat.code()
            ));
            cleanup_unregistered(&mut controller);
            return;
        }
        request = request.with_hook_metadata(hooks);
        crate::logging::log(format!(
            "receiver launch prepare scheduled job={} prompt_bytes={} attachments={}",
            claimed.claim.job().id(),
            plan.initial_prompt().len(),
            local_attachment_paths.len()
        ));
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
            .store_durable_run(DurableReceiverRun::Preparing(
                crate::tui::receiver::PreparingReceiverRun {
                    handle,
                    claimed,
                    staged_attachments,
                    attribution,
                    authority: preparation_authority,
                    pending,
                },
            ));
    }

}
