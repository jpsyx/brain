//! Claim-authorized planning and session registration before process launch.

use std::sync::Arc;

use crate::agent::{AgentController, HookMetadata, LaunchRequest};
use crate::pty_pane::PtyPane;
use crate::state::ReceiverLaunchFailure;
use crate::tui::App;
use crate::tui::receiver::attachments::PreparedReceiverAttachments;
use crate::tui::receiver::{
    ClaimedReceiverRun, DurableReceiverRun, ReceiverSessionRegistration, cleanup_receiver_launch,
};
use crate::tui::state::AppServices;

#[cfg(not(test))]
pub(super) fn receiver_transport(_app: &mut App) -> Box<dyn crate::agent::AgentTransport> {
    Box::new(PtyPane::new(24, 80))
}

#[cfg(test)]
pub(super) fn receiver_transport(app: &mut App) -> Box<dyn crate::agent::AgentTransport> {
    app.brain
        .take_receiver_transport()
        .unwrap_or_else(|| Box::new(PtyPane::new(24, 80)))
}

pub(super) fn cleanup_unregistered(controller: &mut AgentController) {
    if let Err(error) = cleanup_receiver_launch(
        None::<ReceiverSessionRegistration<'_, AppServices>>,
        controller,
    ) {
        super::diag::failed("launch-cleanup", error.as_ref());
    }
}

impl App {
    pub(super) fn receiver_observation_path(&self, instance: &str) -> std::path::PathBuf {
        self.context
            .workspace()
            .paths()
            .receiver_observations_dir()
            .join(format!("{instance}.json"))
    }

    pub(super) fn launch_claimed_receiver_run_with_attachments(
        &mut self,
        claimed: ClaimedReceiverRun,
        staged_attachments: PreparedReceiverAttachments,
    ) {
        self.schedule_claimed_receiver_run_with_attachments(claimed, staged_attachments);
        #[cfg(test)]
        if self.brain.deterministic_pending_drain() {
            self.drain_preparing_receiver_for_test();
        }
    }

    fn schedule_claimed_receiver_run_with_attachments(
        &mut self,
        claimed: ClaimedReceiverRun,
        staged_attachments: PreparedReceiverAttachments,
    ) {
        let preparation_authority = super::preparation::PreparationAuthority::begin(
            1,
            std::time::Instant::now(),
        );
        let local_attachment_paths = staged_attachments
            .staged()
            .iter()
            .map(|attachment| attachment.path.as_deref())
            .collect::<Option<Vec<_>>>();
        if local_attachment_paths
            .as_ref()
            .is_none_or(|paths| paths.len() != claimed.claim.job().inbound().attachments.len())
        {
            crate::logging::log("receiver attachment prompt preparation failed");
            if let Err(error) =
                self.retry_receiver_owner_now(&claimed.claim, ReceiverLaunchFailure::Planning)
            {
                super::diag::failed("launch-retry", error.as_ref());
            }
            return;
        }
        let capability_plan = self.launch_capability_plan();
        #[cfg(test)]
        self.receiver.run_launch_boundary_hook(
            crate::tui::receiver::ReceiverLaunchBoundary::CapabilityPlanning,
        );
        match self.authorize_receiver_owner_now(&claimed.claim) {
            Ok(Some(_)) => {
                let gate = preparation_authority.check(
                    std::time::Instant::now(),
                    true,
                    1,
                    true,
                );
                if gate != super::preparation::PreparationGate::Authorized {
                    let cat = crate::agent::classify_stage_failure(
                        crate::agent::LaunchFailureStage::AuthorityLost,
                    );
                    crate::logging::log(format!(
                        "receiver preparation authority lost category={}",
                        cat.code()
                    ));
                    super::diag::note("launch", "preparation-budget-expired");
                    return;
                }
            }
            Ok(None) => {
                super::diag::note("launch", "owner-lost-capability");
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver post-capability claim validation failed: {error:#}"
                ));
                self.receiver
                    .store_durable_run(DurableReceiverRun::Claimed(claimed));
                return;
            }
        }
        let capability_plan = match capability_plan {
            Ok(plan) => plan,
            Err(error) => {
                crate::logging::log(format!(
                    "receiver launch capability planning failed: {error:#}"
                ));
                if let Err(error) =
                    self.retry_receiver_owner_now(&claimed.claim, ReceiverLaunchFailure::Planning)
                {
                    super::diag::failed("launch-retry", error.as_ref());
                }
                return;
            }
        };

        let transport = receiver_transport(self);
        let actor = claimed.claim.job().inbound().actor.clone();
        let controller = self.controller_for_transport(actor, transport);
        let now = std::time::Instant::now();
        let Some(budget) = crate::agent::Budget::for_duration(
            now,
            preparation_authority.remaining(now),
        ) else {
            let cat = crate::agent::classify_stage_failure(
                crate::agent::LaunchFailureStage::AuthorityLost,
            );
            crate::logging::log(format!(
                "receiver preparation budget exhausted before probe category={}",
                cat.code()
            ));
            super::diag::note("launch", "preparation-budget-expired");
            return;
        };
        let cancel = crate::agent::CancelToken::new();
        let resume_candidate = super::resume::candidate_session(&controller, &claimed);
        let pending = crate::agent::PendingLaunch::spawn(
            1,
            cancel.clone(),
            move |worker_cancel| {
                let availability = controller.ensure_available_with(budget, &worker_cancel);
                let resume_exists = if availability.is_ok() {
                    resume_candidate.as_ref().map(|session| {
                        controller.resume_candidate_exists_with(session, budget, &worker_cancel)
                    })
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
            .store_durable_run(DurableReceiverRun::Probing(
                crate::tui::receiver::ProbingReceiverRun {
                    claimed,
                    staged_attachments,
                    capability_plan,
                    authority: preparation_authority,
                    budget,
                    cancel,
                    pending,
                },
            ));
    }

    pub(super) fn poll_probing_receiver_run(
        &mut self,
        mut probe: crate::tui::receiver::ProbingReceiverRun,
        receiver_enabled: bool,
    ) {
        let gate = probe
            .authority
            .check(std::time::Instant::now(), receiver_enabled, 1, true);
        if gate != super::preparation::PreparationGate::Authorized {
            let cat = crate::agent::classify_stage_failure(
                crate::agent::LaunchFailureStage::AuthorityLost,
            );
            crate::logging::log(format!(
                "receiver async probe aborted category={} gate={gate:?}",
                cat.code()
            ));
            probe.pending.cancel();
            return;
        }
        let Some(outcome) = probe.pending.try_poll() else {
            self.receiver
                .store_durable_run(DurableReceiverRun::Probing(probe));
            return;
        };
        let (mut controller, availability, probed_resume) = match outcome {
            Ok(crate::tui::receiver::ProbedReceiverController {
                controller,
                availability,
                resume_exists,
            }) => (controller, availability, resume_exists),
            Err(error) => {
                crate::logging::log(format!("receiver probe worker failed: {error}"));
                if let Err(retry_error) = self
                    .retry_receiver_owner_now(&probe.claimed.claim, ReceiverLaunchFailure::Planning)
                {
                    super::diag::failed("launch-retry", retry_error.as_ref());
                }
                return;
            }
        };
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
                    1,
                    true,
                );
                if gate != super::preparation::PreparationGate::Authorized {
                    let cat = crate::agent::classify_stage_failure(
                        crate::agent::LaunchFailureStage::AuthorityLost,
                    );
                    crate::logging::log(format!(
                        "receiver preparation authority lost category={}",
                        cat.code()
                    ));
                    super::diag::note("launch", "preparation-budget-expired");
                    return;
                }
            }
            Ok(None) => {
                super::diag::note("launch", "owner-lost-availability");
                cleanup_unregistered(&mut controller);
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver post-availability claim validation failed: {error:#}"
                ));
                cleanup_unregistered(&mut controller);
                self.receiver
                    .store_durable_run(DurableReceiverRun::Claimed(claimed));
                return;
            }
        }
        if let Err(error) = availability {
            crate::logging::log(format!("receiver frontend unavailable: {error}"));
            cleanup_unregistered(&mut controller);
            if let Err(error) =
                self.retry_receiver_owner_now(&claimed.claim, ReceiverLaunchFailure::Planning)
            {
                super::diag::failed("launch-retry", error.as_ref());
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
        let resume = super::resume::decide_with_probe_result(
            &controller,
            &self.services,
            &claimed,
            pid,
            &scope,
            probed_resume,
            |boundary| {
                #[cfg(test)]
                receiver.run_launch_boundary_hook(match boundary {
                    super::resume::ReceiverResumeBoundary::Validation => {
                        crate::tui::receiver::ReceiverLaunchBoundary::ResumeValidation
                    }
                    super::resume::ReceiverResumeBoundary::Registration => {
                        crate::tui::receiver::ReceiverLaunchBoundary::Registration
                    }
                });
                #[cfg(not(test))]
                let _ = boundary;
            },
        );
        let (resume_session, resume_registration) = match resume {
            super::resume::ReceiverResumeDecision::Fresh => (None, None),
            super::resume::ReceiverResumeDecision::Registered {
                session,
                registration,
            } => (Some(session), Some(registration)),
            super::resume::ReceiverResumeDecision::Lost => {
                super::diag::note("launch", "resume-owner-lost");
                cleanup_unregistered(&mut controller);
                return;
            }
            super::resume::ReceiverResumeDecision::Deferred => {
                cleanup_unregistered(&mut controller);
                self.receiver
                    .store_durable_run(DurableReceiverRun::Claimed(claimed));
                return;
            }
            super::resume::ReceiverResumeDecision::ValidationFailed => {
                cleanup_unregistered(&mut controller);
                if let Err(error) = self
                    .retry_receiver_owner_now(&claimed.claim, ReceiverLaunchFailure::Planning)
                {
                    super::diag::failed("launch-retry", error.as_ref());
                }
                return;
            }
            super::resume::ReceiverResumeDecision::RegistrationFailed => {
                cleanup_unregistered(&mut controller);
                if let Err(error) = self
                    .retry_receiver_owner_now(&claimed.claim, ReceiverLaunchFailure::Registration)
                {
                    super::diag::failed("launch-retry", error.as_ref());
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
            super::diag::note("launch", "planning-failed");
            if let Some(registration) = resume_registration {
                if let Err(error) = registration.cleanup() {
                    super::diag::failed("launch-cleanup", error.as_ref());
                }
            }
            cleanup_unregistered(&mut controller);
            if let Err(error) =
                self.retry_receiver_owner_now(&claimed.claim, ReceiverLaunchFailure::Planning)
            {
                super::diag::failed("launch-retry", error.as_ref());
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
                    super::diag::note("launch", "owner-lost-registration");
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
                        super::diag::failed("launch-retry", error.as_ref());
                    }
                    return;
                }
            }
        };

        let owner = match self.authorize_receiver_owner_now(&claimed.claim) {
            Ok(Some(owner)) if self.receiver.is_enabled() => owner,
            Ok(Some(_)) => {
                if let Err(error) = registration.cleanup() {
                    super::diag::failed("launch-cleanup", error.as_ref());
                }
                if let Err(error) = controller.shutdown() {
                    super::diag::failed("launch-shutdown", &error);
                }
                self.receiver
                    .store_durable_run(DurableReceiverRun::Claimed(claimed));
                return;
            }
            Ok(None) => {
                if let Err(error) = registration.cleanup() {
                    super::diag::failed("launch-cleanup", error.as_ref());
                }
                if let Err(error) = controller.shutdown() {
                    super::diag::failed("launch-shutdown", &error);
                }
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver pre-launch claim validation failed: {error:#}"
                ));
                if let Err(error) = registration.cleanup() {
                    super::diag::failed("launch-cleanup", error.as_ref());
                }
                if let Err(error) = controller.shutdown() {
                    super::diag::failed("launch-shutdown", &error);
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
                    super::diag::failed("launch-cleanup", error.as_ref());
                }
                if let Err(error) = controller.shutdown() {
                    super::diag::failed("launch-shutdown", &error);
                }
                return;
            }
            Err(error) => {
                crate::logging::log(format!("receiver launch preparation failed: {error:#}"));
                if let Err(error) = registration.cleanup() {
                    super::diag::failed("launch-cleanup", error.as_ref());
                }
                if let Err(error) = controller.shutdown() {
                    super::diag::failed("launch-shutdown", &error);
                }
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
            .store_durable_run(DurableReceiverRun::Preparing(
                crate::tui::receiver::PreparingReceiverRun {
                    claimed,
                    staged_attachments,
                    attribution,
                    authority: preparation_authority,
                    pending,
                },
            ));
    }

    #[cfg(test)]
    pub(super) fn drain_preparing_receiver_for_test(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            let run = self.receiver.take_durable_run();
            match run {
                DurableReceiverRun::Probing(probe) => {
                    let enabled = self.receiver.is_enabled();
                    self.poll_probing_receiver_run(probe, enabled);
                    if !self.receiver.durable_run_kind_is_preparing() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                DurableReceiverRun::Preparing(prep) => {
                    let enabled = self.receiver.is_enabled();
                    self.poll_preparing_receiver_run(prep, enabled);
                    if !self.receiver.durable_run_kind_is_preparing() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                DurableReceiverRun::RecoveryProbing(probe) => {
                    let enabled = self.receiver.is_enabled();
                    self.poll_probing_recovery_run(probe, enabled);
                    if !self.receiver.durable_run_kind_is_preparing() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                DurableReceiverRun::RecoveryPreparing(prep) => {
                    let enabled = self.receiver.is_enabled();
                    self.poll_preparing_recovery_run(prep, enabled);
                    if !self.receiver.durable_run_kind_is_preparing() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                other => {
                    self.receiver.store_durable_run(other);
                    break;
                }
            }
        }
    }

    pub(super) fn poll_preparing_receiver_run(
        &mut self,
        mut prep: crate::tui::receiver::PreparingReceiverRun,
        receiver_enabled: bool,
    ) {
        let gate = prep
            .authority
            .check(std::time::Instant::now(), receiver_enabled, 1, true);
        if gate != super::preparation::PreparationGate::Authorized {
            let cat = crate::agent::classify_stage_failure(
                crate::agent::LaunchFailureStage::AuthorityLost,
            );
            crate::logging::log(format!(
                "receiver async preparation aborted category={} gate={gate:?}",
                cat.code()
            ));
            prep.pending.cancel();
            let _ = self.services.release_receiver_session(&prep.attribution);
            return;
        }
        match self.authorize_receiver_owner_now(&prep.claimed.claim) {
            Ok(Some(_)) => {}
            Ok(None) => {
                prep.pending.cancel();
                let _ = self.services.release_receiver_session(&prep.attribution);
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver preparing claim validation failed: {error:#}"
                ));
                self.receiver
                    .store_durable_run(DurableReceiverRun::Preparing(prep));
                return;
            }
        }
        let Some(outcome) = prep.pending.try_poll() else {
            self.receiver
                .store_durable_run(DurableReceiverRun::Preparing(prep));
            return;
        };
        let registration =
            ReceiverSessionRegistration::from_committed(&self.services, prep.attribution);
        match outcome {
            Ok(crate::tui::receiver::PreparedReceiverController {
                controller,
                prepared,
            }) => {
                super::launch_effects::ReceiverLaunchEffects::new(
                    &mut self.brain,
                    &mut self.receiver,
                    &self.services,
                )
                .spawn_prepared(
                    prep.claimed,
                    prep.staged_attachments,
                    registration,
                    controller,
                    prepared,
                );
            }
            Err(error) => {
                crate::logging::log(format!("receiver async preparation failed: {error}"));
                let _ = registration.cleanup();
                if let Err(error) =
                    self.retry_receiver_owner_now(&prep.claimed.claim, ReceiverLaunchFailure::Spawn)
                {
                    super::diag::failed("launch-retry", error.as_ref());
                }
            }
        }
    }

    pub(super) fn receiver_hook_metadata(
        &self,
        claimed: &ClaimedReceiverRun,
        pid: i32,
    ) -> HookMetadata {
        HookMetadata::new(vec![
            (
                "BRAIN_INSTANCE_ID".to_owned(),
                claimed.identity.instance().to_owned(),
            ),
            ("BRAIN_PID".to_owned(), pid.to_string()),
            (
                "BRAIN_STATE_DB".to_owned(),
                self.context.state_db_path().display().to_string(),
            ),
            (
                "BRAIN_RESPONSE_ID".to_owned(),
                claimed.identity.instance().to_owned(),
            ),
            (
                "BRAIN_RESPONSE_DIR".to_owned(),
                self.context
                    .workspace()
                    .paths()
                    .responses_dir()
                    .display()
                    .to_string(),
            ),
            (
                "BRAIN_RECEIVER_JOB_TOKEN".to_owned(),
                claimed.claim.job().token().to_string(),
            ),
            (
                "BRAIN_RECEIVER_OBSERVATION_PATH".to_owned(),
                self.context
                    .workspace()
                    .paths()
                    .receiver_observations_dir()
                    .join(format!("{}.json", claimed.identity.instance()))
                    .display()
                    .to_string(),
            ),
        ])
    }
}
