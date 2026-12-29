//! Process spawn and background receiver-tab allocation effects.

use crate::agent::{AgentController, PreparedLaunch};
use crate::state::ReceiverLaunchFailure;
use crate::tui::receiver::attachments::PreparedReceiverAttachments;
use crate::tui::receiver::{
    ClaimedReceiverRun, DurableReceiverRun, LaunchCleanupPendingReceiverRun, ReceiverRuntime,
    ReceiverSessionRegistration,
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
        let launch = controller.spawn_prepared(prepared);
        #[cfg(test)]
        receiver.run_launch_boundary_hook(crate::tui::receiver::ReceiverLaunchBoundary::Spawn);
        if let Err(error) = launch {
            crate::logging::log(format!(
                "receiver process spawn failed: {}",
                error.log_detail()
            ));
            let _ = brain.admissions_mut().remove(handle);
            // An owned spawn may already have failed shutdown. Preserve that
            // uncertainty durably before allowing a later cleanup retry.
            let retain_cleanup = controller.has_pending_cleanup()
                || controller.shutdown().is_err()
                || controller.has_pending_cleanup();
            if retain_cleanup {
                // Preserve exact receiver registration, attachment staging, and
                // controller ownership inside the durable receiver state machine
                // until shutdown and revocation are confirmed. Never pre-spawn
                // retry uncertain work or dump into a brain Additional slot.
                let attribution = registration.commit();
                let now_ms = u64::try_from(services.utc_now().timestamp_millis()).unwrap_or(0);
                let fenced_session_id = match services.fence_uncertain_ordinary_launch(
                    claimed.claim.job().id(),
                    claimed.claim.job().token(),
                    claimed.claim.claim().owner(),
                    &attribution,
                    now_ms,
                ) {
                    Ok(session_id) => session_id,
                    Err(fence_err) => {
                        super::diag::failed("launch-effects-fence", fence_err.as_ref());
                        None
                    }
                };
                receiver.store_durable_run(DurableReceiverRun::LaunchCleanupPending(
                    LaunchCleanupPendingReceiverRun {
                        claimed,
                        attribution,
                        controller,
                        _attachments: staged_attachments,
                        fenced_session_id,
                        shutdown_complete: false,
                        artifacts_removed: false,
                        defer_once: true,
                    },
                ));
                return;
            }
            if let Err(session_err) = registration.cleanup() {
                super::diag::failed("launch-effects-session-cleanup", session_err.as_ref());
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
                preserve_successful_spawn(
                    services,
                    receiver,
                    claimed,
                    staged_attachments,
                    registration,
                    controller,
                );
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver post-spawn claim validation failed: {error:#}"
                ));
                let _ = brain.admissions_mut().remove(handle);
                preserve_successful_spawn(
                    services,
                    receiver,
                    claimed,
                    staged_attachments,
                    registration,
                    controller,
                );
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
                preserve_successful_spawn(
                    services,
                    receiver,
                    claimed,
                    staged_attachments,
                    registration,
                    controller,
                );
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver launch observation commit failed: {error:#}"
                ));
                let _ = brain.admissions_mut().remove(handle);
                preserve_successful_spawn(
                    services,
                    receiver,
                    claimed,
                    staged_attachments,
                    registration,
                    controller,
                );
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
    services: &AppServices,
    receiver: &mut ReceiverRuntime,
    claimed: ClaimedReceiverRun,
    staged_attachments: PreparedReceiverAttachments,
    registration: ReceiverSessionRegistration<'_, AppServices>,
    mut controller: AgentController,
) {
    super::diag::note("launch-effects", "preserve-spawn-shutdown");
    // Preserve non-claimable correlation when post-spawn ownership/commit fails.
    let attribution = registration.commit();
    // Shut down and revoke grant BEFORE reading the locked session ID for
    // fencing so no post-fence pre-revoke_grant hook rotation can race it.
    let shutdown_complete = controller.shutdown().is_ok() && !controller.has_pending_cleanup();
    let now_ms = u64::try_from(services.utc_now().timestamp_millis()).unwrap_or(0);
    let fenced_session_id = match services.fence_uncertain_ordinary_launch(
        claimed.claim.job().id(),
        claimed.claim.job().token(),
        claimed.claim.claim().owner(),
        &attribution,
        now_ms,
    ) {
        Ok(session_id) => session_id,
        Err(fence_err) => {
            super::diag::failed("preserve-spawn-fence", fence_err.as_ref());
            None
        }
    };
    receiver.store_durable_run(DurableReceiverRun::LaunchCleanupPending(
        LaunchCleanupPendingReceiverRun {
            claimed,
            attribution,
            controller,
            _attachments: staged_attachments,
            fenced_session_id,
            shutdown_complete,
            artifacts_removed: false,
            defer_once: !shutdown_complete,
        },
    ));
}
