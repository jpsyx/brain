//! Collect a finished recovery worker without releasing its registration.

use crate::state::ReceiverRecoveryFailure;
use crate::tui::App;
use crate::tui::receiver::{
    DurableReceiverRun, IssuedRecoveryRun, ReceiverAnswerControllerCleanup, SpawnedRecoveryRun,
    SpawnedRecoveryStage,
};
use crate::tui::state::AdmissionPhase;

mod activation;
mod cleanup;

impl App {
    pub(in crate::tui::app_brain::receiver) fn poll_issued_recovery_run(
        &mut self,
        mut issued: IssuedRecoveryRun,
    ) {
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
            ) != super::super::preparation::PreparationGate::Authorized
        {
            issued.cancel();
        }
        if !issued.spawn.is_finished() {
            if !issued.canceled
                && matches!(
                    self.recovery_owner_decision(&issued.claimed),
                    super::RecoveryOwnerDecision::Lost
                )
            {
                issued.cancel();
            }
            self.receiver
                .store_durable_run(DurableReceiverRun::RecoveryIssued(issued));
            return;
        }
        let (mut ready, result) = issued.join(self);
        #[cfg(test)]
        ready
            .app
            .receiver
            .run_launch_boundary_hook(crate::tui::receiver::ReceiverLaunchBoundary::Spawn);
        match result {
            Some(Err(error)) => {
                crate::logging::log(format!(
                    "receiver recovery failed boundary=process-spawn detail={}",
                    error.log_detail()
                ));
                ready.reported_failure();
            }
            Some(Ok(())) | None => ready.advance(),
        }
    }

    pub(in crate::tui::app_brain::receiver) fn collect_recovery_for_shutdown(
        &mut self,
        issued: IssuedRecoveryRun,
    ) {
        drop(issued.join(self));
    }

    pub(in crate::tui::app_brain::receiver) fn continue_spawned_receiver_recovery(
        &mut self,
        run: SpawnedRecoveryRun,
    ) {
        RecoveryHandoff {
            app: self,
            pending: Some(run),
        }
        .advance();
    }

    pub(in crate::tui::app_brain::receiver) fn retire_detached_recovery(
        &mut self,
        run: &SpawnedRecoveryRun,
    ) {
        if matches!(run.stage, SpawnedRecoveryStage::CleanupDetached(_))
            && [AdmissionPhase::Starting, AdmissionPhase::Closing]
                .into_iter()
                .any(|phase| {
                    self.brain.receiver_destination_matches(
                        run.handle,
                        run.claimed.claim.job().id(),
                        phase,
                    )
                })
        {
            self.retire_unattached_receiver_admission(run.handle);
        }
    }
}

impl IssuedRecoveryRun {
    fn join(
        self,
        app: &mut App,
    ) -> (
        RecoveryHandoff<'_>,
        Option<Result<(), crate::agent::AgentError>>,
    ) {
        let (controller, result) = self.spawn.finish_worker();
        let result = if self.canceled { None } else { result.ok() };
        let stage = if matches!(result, Some(Ok(()))) {
            SpawnedRecoveryStage::PostSpawnOwner(controller)
        } else {
            // Panic can follow transport entry. Only a reported error may
            // take the confirmed rollback path.
            SpawnedRecoveryStage::CleanupDetached(controller)
        };
        let run = SpawnedRecoveryRun {
            handle: self.handle,
            authority: self.authority,
            answer_won: self.answer_won,
            claimed: self.claimed,
            attribution: self.attribution,
            pid: self.pid,
            stage,
            durable_launch_committed: false,
            cleanup_authority: self.cleanup_authority,
            shutdown_complete: false,
            artifacts_removed: false,
            defer_once: false,
        };
        (
            RecoveryHandoff {
                app,
                pending: Some(run),
            },
            result,
        )
    }
}

/// Retain custody across every fallible boundary, including an interrupted
/// authorization after tab installation.
struct RecoveryHandoff<'a> {
    app: &'a mut App,
    pending: Option<SpawnedRecoveryRun>,
}

impl RecoveryHandoff<'_> {
    fn reported_failure(&mut self) {
        let run = self.pending.as_mut().expect("collected recovery");
        self.app.retire_detached_recovery(run);
        let SpawnedRecoveryStage::CleanupDetached(controller) = &mut run.stage else {
            unreachable!("failed worker has no tab");
        };
        if controller.has_pending_cleanup()
            || controller.shutdown_interactive() != Ok(true)
            || controller.has_pending_cleanup()
        {
            return;
        }
        run.shutdown_complete = true;
        let failure = super::shutdown_failure_or(
            &self.app.services.release_receiver_session(&run.attribution),
            ReceiverRecoveryFailure::Spawn,
        );
        self.app
            .fail_receiver_recovery_attempt(&run.claimed.claim, failure);
        self.pending = None;
    }

    fn advance(&mut self) {
        let run = self.pending.as_mut().expect("pending recovery");
        if run.defer_once {
            run.defer_once = false;
            return;
        }
        match self.app.recovery_activation(run) {
            activation::Step::Deferred => return,
            activation::Step::Active(tab_id) => {
                let active = self
                    .pending
                    .take()
                    .expect("authorized recovery")
                    .into_active(tab_id);
                self.app
                    .receiver
                    .store_durable_run(DurableReceiverRun::Active(active));
                return;
            }
            activation::Step::Cleanup => run.cancel(),
        }
        self.app.retire_detached_recovery(run);
        if run.answer_won {
            self.park_answer();
        } else if self.app.try_spawned_recovery_cleanup(run) {
            self.pending = None;
        } else {
            run.defer_once = true;
        }
    }

    fn park_answer(&mut self) {
        if !self.app.receiver.has_answer_controller_cleanup_capacity() {
            return;
        }
        let run = self.pending.as_mut().expect("answered recovery");
        let crate::tui::model::BrainTab::Session(tab_id) = run.handle.tab else {
            unreachable!("receiver admission is a session")
        };
        let SpawnedRecoveryStage::CleanupDetached(controller) =
            std::mem::replace(&mut run.stage, SpawnedRecoveryStage::CleanupTabRemoved)
        else {
            unreachable!("only an unattached answer needs a controller handoff")
        };
        let active = self
            .pending
            .take()
            .expect("answered recovery")
            .into_active(tab_id);
        self.app
            .receiver
            .push_answer_controller_cleanup(ReceiverAnswerControllerCleanup {
                active,
                controller,
                shutdown_confirmed: false,
            });
        self.app
            .continue_oldest_receiver_answer_controller_cleanup();
    }
}

impl Drop for RecoveryHandoff<'_> {
    fn drop(&mut self) {
        if let Some(mut run) = self.pending.take() {
            if std::thread::panicking() {
                run.cancel();
            }
            self.app
                .receiver
                .store_durable_run(DurableReceiverRun::RecoverySpawned(run));
        }
    }
}
