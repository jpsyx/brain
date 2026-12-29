//! Claim-authorized planning and session registration before process launch.

use crate::agent::{AgentController, HookMetadata};
use crate::pty_pane::PtyPane;
use crate::state::ReceiverLaunchFailure;
use crate::tui::App;
use crate::tui::receiver::attachments::PreparedReceiverAttachments;
use crate::tui::receiver::{
    ClaimedReceiverRun, DurableReceiverRun, ReceiverSessionRegistration, cleanup_receiver_launch,
};
use crate::tui::state::AppServices;

/// Receiver runs always have a remote channel.
pub(super) const fn receiver_role(
    channel: crate::actor::Channel,
) -> (crate::ownership::model::SessionRole, &'static str) {
    use crate::ownership::model::SessionRole;
    match channel {
        crate::actor::Channel::Email => (SessionRole::Email, "Email"),
        crate::actor::Channel::Sms | crate::actor::Channel::Interactive => {
            (SessionRole::Sms, "SMS")
        }
    }
}

mod preparing;
mod probing;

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
        let preparation_started = std::time::Instant::now();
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
                let gate = super::preparation::PreparationAuthority::begin(0, preparation_started)
                    .check(std::time::Instant::now(), true, 0, true);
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

        let handle = match self.admit_receiver_attempt(
            claimed.claim.job().id(),
            claimed.claim.job().inbound().channel,
        ) {
            Ok(handle) => handle,
            Err(error) => {
                crate::logging::log(format!("receiver probe admission failed: {error}"));
                if let Err(retry_error) =
                    self.retry_receiver_owner_now(&claimed.claim, ReceiverLaunchFailure::Planning)
                {
                    super::diag::failed("launch-retry", retry_error.as_ref());
                }
                return;
            }
        };
        let preparation_authority =
            super::preparation::PreparationAuthority::begin(handle.generation, preparation_started);

        let transport = receiver_transport(self);
        let actor = claimed.claim.job().inbound().actor.clone();
        let controller = self.controller_for_transport(actor, transport);
        let now = std::time::Instant::now();
        let Some(budget) = crate::agent::Budget::for_duration(
            now,
            preparation_authority.remaining(now),
        ) else {
            self.retire_unattached_receiver_admission(handle);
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
            handle.generation,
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
                    handle,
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
