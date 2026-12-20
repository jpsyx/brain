//! Process spawn and background receiver-tab allocation effects.

use crate::agent::{AgentController, PreparedLaunch};
use crate::state::ReceiverLaunchFailure;
use crate::tui::receiver::attachments::PreparedReceiverAttachments;
use crate::tui::receiver::{
    ClaimedReceiverRun, DurableReceiverRun, ReceiverRuntime, ReceiverSessionRegistration,
    cleanup_receiver_launch,
};
use crate::tui::state::{AppServices, BrainPanelState};

pub(super) struct ReceiverLaunchEffects<'app> {
    brain: &'app mut BrainPanelState,
    receiver: &'app mut ReceiverRuntime,
    services: &'app AppServices,
}

impl<'app> ReceiverLaunchEffects<'app> {
    pub(super) fn new(
        brain: &'app mut BrainPanelState,
        receiver: &'app mut ReceiverRuntime,
        services: &'app AppServices,
    ) -> Self {
        Self {
            brain,
            receiver,
            services,
        }
    }

    pub(super) fn spawn_prepared(
        self,
        handle: crate::tui::model::SessionHandle,
        claimed: ClaimedReceiverRun,
        staged_attachments: PreparedReceiverAttachments,
        registration: ReceiverSessionRegistration<'_, AppServices>,
        mut controller: AgentController,
        prepared: PreparedLaunch,
    ) {
        let Self {
            brain,
            receiver,
            services,
        } = self;
        let job_id = claimed.claim.job().id();
        let launch = controller.spawn_prepared(prepared);
        #[cfg(test)]
        receiver.run_launch_boundary_hook(crate::tui::receiver::ReceiverLaunchBoundary::Spawn);
        if let Err(error) = launch {
            crate::logging::log(format!("receiver process spawn failed: {error}"));
            let _ = brain.admissions_mut().remove(handle);
            let shutdown_failed = cleanup_receiver_launch(Some(registration), &mut controller).is_err();
            if shutdown_failed || controller.has_pending_cleanup() {
                brain.retain_failed_controller(crate::tui::state::RetainedFailedController {
                    target: crate::tui::state::PendingLaunchTarget::Additional(format!(
                        "receiver:{job_id}"
                    )),
                    controller,
                    manual_cleanup: None,
                });
            }
            if let Err(error) = super::ownership::retry_receiver_owner_now(
                services,
                &claimed.claim,
                ReceiverLaunchFailure::Spawn,
            ) {
                super::diag::failed("launch-effects-retry", error.as_ref());
            }
            return;
        }
        let owner = match super::ownership::authorize_receiver_owner_now(services, &claimed.claim) {
            Ok(Some(owner)) => owner,
            Ok(None) => {
                super::diag::note("launch-effects", "post-spawn-owner-lost");
                let _ = brain.admissions_mut().remove(handle);
                preserve_successful_spawn(brain, job_id, registration, controller);
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver post-spawn claim validation failed: {error:#}"
                ));
                let _ = brain.admissions_mut().remove(handle);
                preserve_successful_spawn(brain, job_id, registration, controller);
                return;
            }
        };
        let attribution = registration.attribution();
        let launch_observation = crate::state::ReceiverLaunchObservation {
            token: claimed.claim.job().token(),
            instance: attribution.instance().to_owned(),
            session_id: attribution.registered_session().as_str().to_owned(),
            observed_at_unix_ms: owner.observed_at_unix_ms(),
            authorized_at_unix_ms: owner.observed_at_unix_ms(),
        };
        match services.commit_receiver_job_launch(
            claimed.claim.job().id(),
            claimed.claim.claim().owner(),
            &launch_observation,
        ) {
            Ok(true) => {}
            Ok(false) => {
                super::diag::note("launch-effects", "launch-commit-miss");
                let _ = brain.admissions_mut().remove(handle);
                preserve_successful_spawn(brain, job_id, registration, controller);
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver launch observation commit failed: {error:#}"
                ));
                let _ = brain.admissions_mut().remove(handle);
                preserve_successful_spawn(brain, job_id, registration, controller);
                return;
            }
        }

        let title = super::admission::receiver_tab_title(claimed.claim.job().inbound().channel);
        let tab = brain.attach_admitted_receiver_run(
            handle,
            claimed.claim.job().id(),
            title,
            claimed.identity.instance().to_owned(),
            controller,
        );
        #[cfg(test)]
        receiver.run_launch_boundary_hook(crate::tui::receiver::ReceiverLaunchBoundary::Allocation);
        let tab_id = match tab {
            Ok(tab_id) => tab_id,
            Err(error) => {
                crate::logging::log(format!("receiver tab allocation failed: {error}"));
                let _ = brain.admissions_mut().remove(handle);
                let _ = registration.commit();
                return;
            }
        };
        match super::ownership::authorize_receiver_owner_now(services, &claimed.claim) {
            Ok(Some(_)) => {}
            Ok(None) => {
                super::diag::note("launch-effects", "post-allocation-owner-lost");
                if brain.remove_receiver_run(tab_id).is_none() {
                    super::diag::note("launch-effects", "remove-tab-miss");
                }
                let _ = registration.commit();
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver post-allocation claim validation failed: {error:#}"
                ));
                let _ = brain.remove_receiver_run(tab_id);
                let _ = registration.commit();
                return;
            }
        }
        let attribution = registration.commit();
        receiver.store_durable_run(DurableReceiverRun::Active(
            crate::tui::receiver::ActiveReceiverRun {
                claim: claimed.claim,
                attribution,
                tab_id,
                _attachments: staged_attachments,
            },
        ));
    }
}

fn preserve_successful_spawn(
    brain: &mut BrainPanelState,
    job_id: crate::state::ReceiverJobId,
    registration: ReceiverSessionRegistration<'_, AppServices>,
    mut controller: AgentController,
) {
    super::diag::note("launch-effects", "preserve-spawn-shutdown");
    let _ = registration.commit();
    let shutdown_failed = controller.shutdown().is_err();
    if shutdown_failed || controller.has_pending_cleanup() {
        brain.retain_failed_controller(crate::tui::state::RetainedFailedController {
            target: crate::tui::state::PendingLaunchTarget::Additional(format!(
                "receiver:{job_id}"
            )),
            controller,
            manual_cleanup: None,
        });
    }
}
