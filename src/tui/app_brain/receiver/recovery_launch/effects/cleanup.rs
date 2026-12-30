//! Shutdown-first cleanup for one successfully spawned recovery controller.

use crate::state::ReceiverRecoveryCleanupOutcome;
use crate::tui::App;
use crate::tui::receiver::{ReceiverCleanupAuthority, SpawnedRecoveryRun, SpawnedRecoveryStage};

impl App {
    pub(super) fn try_spawned_recovery_cleanup(&mut self, run: &mut SpawnedRecoveryRun) -> bool {
        if !run.shutdown_complete {
            #[cfg(test)]
            if self
                .receiver
                .take_cleanup_failure(crate::tui::receiver::ReceiverCleanupBoundary::Shutdown)
            {
                return false;
            }
            let shutdown = match &mut run.stage {
                SpawnedRecoveryStage::CleanupDetached(controller) => controller
                    .shutdown_interactive()
                    .map(|stopped| stopped && !controller.has_pending_cleanup()),
                SpawnedRecoveryStage::CleanupTabbed(tab_id) => {
                    self.brain.try_shutdown_receiver_run(
                        *tab_id,
                        run.claimed.claim.job().id(),
                        run.attribution.instance(),
                    )
                }
                SpawnedRecoveryStage::CleanupTabRemoved => Ok(true),
                SpawnedRecoveryStage::PostSpawnOwner(_)
                | SpawnedRecoveryStage::PostAllocationOwner(_) => Ok(false),
            };
            if shutdown.is_ok_and(|stopped| stopped) {
                run.shutdown_complete = true;
            } else {
                return false;
            }
        }

        if matches!(run.stage, SpawnedRecoveryStage::CleanupTabbed(_)) {
            let old_handles = self.brain.projected_handles();
            if self
                .brain
                .remove_shutdown_recovery_run(
                    run.handle,
                    run.claimed.claim.job().id(),
                    run.attribution.instance(),
                )
                .is_none()
            {
                return false;
            }
            self.reconcile_brain_after_change(&old_handles);
            run.stage = SpawnedRecoveryStage::CleanupTabRemoved;
        }

        if !run.artifacts_removed {
            #[cfg(test)]
            if self
                .receiver
                .take_cleanup_failure(crate::tui::receiver::ReceiverCleanupBoundary::Artifacts)
            {
                return false;
            }
            if self
                .cleanup_receiver_instance_files_checked(run.attribution.instance())
                .is_err()
            {
                return false;
            }
            run.artifacts_removed = true;
        }

        if matches!(run.cleanup_authority, ReceiverCleanupAuthority::Unresolved) {
            let now = self.receiver_now_unix_ms();
            match self.services.establish_receiver_spawned_recovery_cleanup(
                run.claimed.claim.job().id(),
                run.claimed.claim.job().token(),
                run.claimed.claim.claim().owner(),
                &run.attribution,
                run.pid,
                now,
            ) {
                Ok(ReceiverRecoveryCleanupOutcome::Exact(effect)) => {
                    run.cleanup_authority = ReceiverCleanupAuthority::Exact(effect);
                }
                Ok(ReceiverRecoveryCleanupOutcome::Changed) => {
                    // The launch write can have committed despite a caller error.
                    // A changed registration or PID never authorizes a release.
                    super::super::super::diag::note("spawned-cleanup", "establish-changed");
                    return false;
                }
                Err(error) => {
                    super::super::super::diag::failed("spawned-cleanup-establish", error.as_ref());
                    return false;
                }
            }
        }
        #[cfg(test)]
        if self
            .receiver
            .take_cleanup_failure(crate::tui::receiver::ReceiverCleanupBoundary::Acknowledgement)
        {
            return false;
        }
        let ReceiverCleanupAuthority::Exact(effect) = &run.cleanup_authority else {
            unreachable!("spawned cleanup authority was established above");
        };
        let now = self.receiver_now_unix_ms();
        matches!(
            self.services
                .acknowledge_receiver_recovery_cleanup(effect, now),
            Ok(true)
        )
    }
}
