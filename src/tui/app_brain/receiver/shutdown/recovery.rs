//! Ordered shutdown preserves the exact recovery fence for restart.

use crate::tui::App;
use crate::tui::receiver::{
    DurableReceiverRun, ReceiverCleanupAuthority, SpawnedRecoveryRun, SpawnedRecoveryStage,
};

impl App {
    pub(super) fn shutdown_spawned_recovery_run(&mut self, mut spawned: SpawnedRecoveryRun) {
        self.services.shutdown_receiver_attachments();
        spawned.cancel();
        self.retire_detached_recovery(&spawned);
        if !self.finish_recovery_shutdown(&mut spawned) {
            crate::logging::log("receiver shutdown retained spawned recovery for retry");
            self.receiver
                .store_durable_run(DurableReceiverRun::RecoverySpawned(spawned));
        }
    }

    fn finish_recovery_shutdown(&mut self, spawned: &mut SpawnedRecoveryRun) -> bool {
        let job = spawned.claimed.claim.job();
        let instance = spawned.attribution.instance();
        if !spawned.shutdown_complete {
            let shutdown = match &mut spawned.stage {
                SpawnedRecoveryStage::CleanupDetached(controller) => controller
                    .shutdown()
                    .map(|()| !controller.has_pending_cleanup()),
                SpawnedRecoveryStage::CleanupTabbed(tab_id) => {
                    self.brain
                        .shutdown_receiver_run(*tab_id, job.id(), instance)
                }
                SpawnedRecoveryStage::CleanupTabRemoved => Ok(true),
                SpawnedRecoveryStage::PostSpawnOwner(_)
                | SpawnedRecoveryStage::PostAllocationOwner(_) => {
                    unreachable!("shutdown revoked recovery activation")
                }
            };
            if shutdown != Ok(true) {
                return false;
            }
            spawned.shutdown_complete = true;
        }
        if matches!(spawned.stage, SpawnedRecoveryStage::CleanupTabbed(_)) {
            if self
                .brain
                .remove_shutdown_recovery_run(spawned.handle, job.id(), instance)
                .is_none()
            {
                return false;
            }
            spawned.stage = SpawnedRecoveryStage::CleanupTabRemoved;
        }
        if spawned.answer_won {
            if !matches!(
                self.services
                    .acknowledge_receiver_answer_controller_shutdown(
                        job.id(),
                        job.token(),
                        instance,
                        spawned.pid,
                        self.receiver_now_unix_ms(),
                    ),
                Ok(true)
            ) {
                return false;
            }
            self.continue_receiver_answer_cleanup_for(job.id());
            return true;
        }
        if !spawned.artifacts_removed {
            if self
                .cleanup_receiver_instance_files_checked(instance)
                .is_err()
            {
                return false;
            }
            spawned.artifacts_removed = true;
        }
        if matches!(
            spawned.cleanup_authority,
            ReceiverCleanupAuthority::Unresolved
        ) {
            let now = self.receiver_now_unix_ms();
            match self.services.establish_receiver_spawned_recovery_cleanup(
                job.id(),
                job.token(),
                spawned.claimed.claim.claim().owner(),
                &spawned.attribution,
                spawned.pid,
                now,
            ) {
                Ok(crate::state::ReceiverRecoveryCleanupOutcome::Exact(_)) => {}
                Ok(crate::state::ReceiverRecoveryCleanupOutcome::Changed) => return false,
                Err(error) => {
                    super::super::diag::failed("shutdown-establish-cleanup", error.as_ref());
                    return false;
                }
            }
        }
        crate::logging::log("receiver shutdown preserved spawned recovery durable evidence");
        true
    }
}
