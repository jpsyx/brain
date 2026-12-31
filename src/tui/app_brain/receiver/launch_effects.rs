//! Settle ordinary receiver spawns without waiting for a running worker.

use crate::state::{ReceiverLaunchFailure, ReceiverLaunchObservation};
use crate::tui::App;
use crate::tui::model::SessionHandle;
use crate::tui::receiver::{
    ActiveReceiverRun, DurableReceiverRun, IssuedReceiverRun, LaunchCleanupPendingReceiverRun,
};
use crate::tui::state::AdmissionPhase;

use super::preparation::PreparationGate;

impl App {
    pub(super) fn poll_issued_receiver_run(&mut self, mut issued: IssuedReceiverRun) {
        let handle = issued.handle;
        if !self.receiver_may_start()
            || issued.authority.check(
                std::time::Instant::now(),
                self.receiver.is_enabled(),
                handle.generation,
                self.brain.receiver_destination_matches(
                    handle,
                    issued.claimed.claim.job().id(),
                    AdmissionPhase::Starting,
                ),
            ) != PreparationGate::Authorized
        {
            issued.cancel();
        }
        if !issued.spawn.is_finished() {
            if !issued.canceled {
                match self.authorize_receiver_owner_now(&issued.claimed.claim) {
                    Ok(Some(_)) => {}
                    Ok(None) => issued.cancel(),
                    Err(error) => {
                        super::diag::failed("issued-owner", error.as_ref());
                        issued.cancel();
                    }
                }
            }
            self.receiver
                .store_durable_run(DurableReceiverRun::Issued(issued));
            return;
        }
        let old_handles = self.brain.projected_handles();
        let mut ready = issued.join(self);
        ready.settle();
        drop(ready);
        self.reconcile_brain_after_change(&old_handles);
    }

    /// Fence the job of a launch that never reached its tab. `false` means that
    /// it may still need a fence, so a later tick must ask again.
    ///
    /// The fence records the session that the launch bound last, so it waits for
    /// a revocation that found the grant's lock held. The next stop retries that.
    pub(super) fn fence_launch_cleanup(
        &self,
        pending: &mut LaunchCleanupPendingReceiverRun,
        boundary: &'static str,
    ) -> bool {
        if pending.fenced_session_id.is_some() {
            return true;
        }
        if pending.controller.grant_lock_was_busy() {
            return false;
        }
        let claim = &pending.claimed.claim;
        match self.services.fence_uncertain_ordinary_launch(
            claim.job().id(),
            claim.job().token(),
            claim.claim().owner(),
            &pending.attribution,
            self.receiver_now_unix_ms(),
        ) {
            Ok(session) => {
                pending.fenced_session_id = session;
                true
            }
            Err(error) => {
                super::diag::failed(boundary, error.as_ref());
                false
            }
        }
    }

    pub(super) fn collect_receiver_for_shutdown(&mut self, issued: IssuedReceiverRun) {
        let old_handles = self.brain.projected_handles();
        drop(issued.join(self));
        self.reconcile_brain_after_change(&old_handles);
    }
}

impl IssuedReceiverRun {
    fn join(self, app: &mut App) -> ReadyReceiverSpawn<'_> {
        let (controller, result) = self.spawn.finish_worker();
        ReadyReceiverSpawn {
            app,
            handle: self.handle,
            canceled: self.canceled,
            result,
            pending: Some(LaunchCleanupPendingReceiverRun {
                claimed: self.claimed,
                attribution: self.attribution,
                controller,
                attachments: self.staged_attachments,
                fenced_session_id: None,
                shutdown_complete: false,
                artifacts_removed: false,
                defer_once: false,
            }),
        }
    }
}

/// Until the exact controller is adopted, every early return or unwind leaves
/// the same job, registration and attachments in the receiver cleanup queue.
struct ReadyReceiverSpawn<'a> {
    app: &'a mut App,
    handle: SessionHandle,
    canceled: bool,
    result: std::thread::Result<Result<(), crate::agent::AgentError>>,
    pending: Option<LaunchCleanupPendingReceiverRun>,
}

impl ReadyReceiverSpawn<'_> {
    fn settle(&mut self) {
        #[cfg(test)]
        self.app
            .receiver
            .run_launch_boundary_hook(crate::tui::receiver::ReceiverLaunchBoundary::Spawn);
        if !self.canceled {
            match &self.result {
                Ok(Ok(())) => self.adopt(),
                Ok(Err(error)) => {
                    crate::logging::log(format!(
                        "receiver process spawn failed: {}",
                        error.log_detail()
                    ));
                    self.failed_spawn();
                }
                Err(_) => super::diag::note("launch-effects", "worker-panic"),
            }
        }
        if self.pending.is_some() {
            self.stop_and_fence();
        }
    }

    fn adopt(&mut self) {
        let pending = self.pending.as_ref().expect("issued launch");
        let claimed = &pending.claimed;
        let owner = match self.app.authorize_receiver_owner_now(&claimed.claim) {
            Ok(Some(owner)) => owner,
            Ok(None) => {
                super::diag::note("launch-effects", "post-spawn-owner-lost");
                return;
            }
            Err(error) => {
                super::diag::failed("post-spawn-owner", error.as_ref());
                return;
            }
        };
        let observation = ReceiverLaunchObservation {
            token: claimed.claim.job().token(),
            instance: pending.attribution.instance().to_owned(),
            session_id: pending.attribution.registered_session().as_str().to_owned(),
            observed_at_unix_ms: owner.observed_at_unix_ms(),
            authorized_at_unix_ms: owner.observed_at_unix_ms(),
        };
        match self.app.services.commit_receiver_job_launch(
            claimed.claim.job().id(),
            claimed.claim.claim().owner(),
            &observation,
        ) {
            Ok(true) => {}
            Ok(false) => {
                super::diag::note("launch-effects", "launch-commit-miss");
                return;
            }
            Err(error) => {
                super::diag::failed("launch-commit", error.as_ref());
                return;
            }
        }
        let Some(slot) = self
            .app
            .brain
            .allocate_admitted_receiver_run(self.handle, claimed.claim.job().id())
        else {
            super::diag::note("launch-effects", "receiver-slot-lost");
            return;
        };
        #[cfg(test)]
        self.app
            .receiver
            .run_launch_boundary_hook(crate::tui::receiver::ReceiverLaunchBoundary::Allocation);
        match super::ownership::authorize_receiver_owner_now(&self.app.services, &claimed.claim) {
            Ok(Some(_)) => {}
            other => {
                if let Err(error) = other {
                    super::diag::failed("post-allocation-owner", error.as_ref());
                }
                // A confirmed stop leaves the committed launch for normal
                // recovery. Otherwise the retained cleanup must fence it.
                let pending = self.pending.as_mut().expect("committed launch");
                if pending.controller.shutdown_interactive() == Ok(true)
                    && !pending.controller.has_pending_cleanup()
                {
                    self.retire_admission();
                    self.pending = None;
                } else {
                    pending.defer_once = true;
                }
                return;
            }
        }
        let title = super::admission::receiver_tab_title(claimed.claim.job().inbound().channel);
        let instance = claimed.identity.instance().to_owned();
        let pending = self.pending.take().expect("committed launch");
        let tab_id = slot.install(title, instance, pending.controller);
        self.app
            .receiver
            .store_durable_run(DurableReceiverRun::Active(ActiveReceiverRun {
                claim: pending.claimed.claim,
                attribution: pending.attribution,
                tab_id,
                local_stop_pending: false,
                _attachments: pending.attachments,
            }));
    }

    fn failed_spawn(&mut self) {
        let pending = self.pending.as_mut().expect("failed launch");
        if pending.controller.has_pending_cleanup()
            || pending.controller.shutdown_interactive() != Ok(true)
            || pending.controller.has_pending_cleanup()
        {
            pending.defer_once = true;
            return;
        }
        self.retire_admission();
        let pending = self.pending.take().expect("stopped launch");
        if let Err(error) = self
            .app
            .services
            .release_receiver_session(&pending.attribution)
        {
            super::diag::failed("launch-effects-session-cleanup", error.as_ref());
        }
        if let Err(error) = self
            .app
            .retry_receiver_owner_now(&pending.claimed.claim, ReceiverLaunchFailure::Spawn)
        {
            super::diag::failed("launch-effects-retry", error.as_ref());
        }
    }

    fn retire_admission(&mut self) {
        let job = self
            .pending
            .as_ref()
            .expect("unattached launch")
            .claimed
            .claim
            .job()
            .id();
        if [AdmissionPhase::Starting, AdmissionPhase::Closing]
            .into_iter()
            .any(|phase| {
                self.app
                    .brain
                    .receiver_destination_matches(self.handle, job, phase)
            })
        {
            self.app.brain.admissions_mut().remove(self.handle);
        }
    }

    fn stop_and_fence(&mut self) {
        let pending = self.pending.as_mut().expect("unadopted launch");
        // Revoke the grant before choosing the session to fence. A previous
        // failed stop must remain fenced until a later tick checks it again.
        if !pending.defer_once {
            pending.shutdown_complete = pending.controller.shutdown_interactive() == Ok(true)
                && !pending.controller.has_pending_cleanup();
            pending.defer_once = !pending.shutdown_complete;
        }
        self.app
            .fence_launch_cleanup(pending, "launch-effects-fence");
    }
}

impl Drop for ReadyReceiverSpawn<'_> {
    fn drop(&mut self) {
        if self.pending.is_some() {
            self.retire_admission();
            let pending = self.pending.take().expect("unadopted launch");
            self.app
                .receiver
                .store_durable_run(DurableReceiverRun::LaunchCleanupPending(pending));
        }
    }
}
