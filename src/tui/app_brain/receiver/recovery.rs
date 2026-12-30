//! Durable reconciliation effects executed against exact local receiver state.

use crate::state::{ReceiverReconciliationAction, ReceiverReconciliationEffect};
use crate::tui::App;
use crate::tui::receiver::{
    ActiveReceiverRun, ClaimedReceiverRun, CleanupPendingReceiverRun, DurableReceiverRun,
    ReceiverCleanupAuthority,
};

impl App {
    pub(super) fn reconcile_receiver_job(&mut self) {
        if self.services.poll_receiver_absent_cleanup() {
            return;
        }
        let now = self.receiver_now_unix_ms();
        // RequeuePreAcceptance would release a possible child's registration.
        // Continue processing established fences until the issued spawn settles.
        let effect = if self.receiver.has_issued_receiver() {
            self.services.pending_receiver_cleanup(None)
        } else {
            self.services.reconcile_next_receiver_job(now)
        };
        match effect {
            Ok(Some(effect)) => self.execute_receiver_reconciliation_effect(&effect),
            Ok(None) => {}
            Err(error) => crate::logging::log(format!(
                "receiver reconciliation failed boundary=durable-store detail={}",
                crate::logging::format_error_chain(error.as_ref())
            )),
        }
    }

    fn execute_receiver_reconciliation_effect(&mut self, effect: &ReceiverReconciliationEffect) {
        let run = self.receiver.take_durable_run();
        match run {
            DurableReceiverRun::Exited(active) if self.effect_matches_active(effect, &active) => {
                self.continue_receiver_cleanup(CleanupPendingReceiverRun {
                    active,
                    effect: effect.clone(),
                    shutdown_complete: true,
                    artifacts_removed: false,
                    defer_once: false,
                });
            }
            DurableReceiverRun::Active(active) if self.effect_matches_active(effect, &active) => {
                self.continue_receiver_cleanup(CleanupPendingReceiverRun {
                    active,
                    effect: effect.clone(),
                    shutdown_complete: false,
                    artifacts_removed: false,
                    defer_once: false,
                });
            }
            DurableReceiverRun::CleanupPending(pending) if pending.effect == *effect => {
                self.continue_receiver_cleanup(pending);
            }
            DurableReceiverRun::Claimed(claimed) if effect_matches_claimed(effect, &claimed) => {
                self.services
                    .cancel_receiver_attachment_stage(claimed.claim.job().id());
                if self
                    .cleanup_receiver_instance_files_checked(claimed.identity.instance())
                    .is_err()
                {
                    self.receiver
                        .store_durable_run(DurableReceiverRun::Claimed(claimed));
                }
            }
            DurableReceiverRun::Probing(probe)
                if effect_matches_claimed(effect, &probe.claimed) =>
            {
                probe.pending.cancel();
                self.services
                    .cancel_receiver_attachment_stage(probe.claimed.claim.job().id());
                let _ =
                    self.cleanup_receiver_instance_files_checked(probe.claimed.identity.instance());
            }
            DurableReceiverRun::Preparing(prep)
                if effect_matches_claimed(effect, &prep.claimed) =>
            {
                prep.pending.cancel();
                let _ = self.services.release_receiver_session(&prep.attribution);
                self.services
                    .cancel_receiver_attachment_stage(prep.claimed.claim.job().id());
                let _ =
                    self.cleanup_receiver_instance_files_checked(prep.claimed.identity.instance());
            }
            DurableReceiverRun::RecoveryClaimed(claimed)
                if effect_matches_claimed(effect, &claimed) =>
            {
                self.services
                    .cancel_receiver_attachment_stage(claimed.claim.job().id());
                if self
                    .cleanup_receiver_instance_files_checked(claimed.identity.instance())
                    .is_err()
                {
                    self.receiver
                        .store_durable_run(DurableReceiverRun::RecoveryClaimed(claimed));
                }
            }
            DurableReceiverRun::RecoveryProbing(probe)
                if effect_matches_claimed(effect, &probe.claimed) =>
            {
                probe.pending.cancel();
                self.services
                    .cancel_receiver_attachment_stage(probe.claimed.claim.job().id());
                let _ =
                    self.cleanup_receiver_instance_files_checked(probe.claimed.identity.instance());
            }
            DurableReceiverRun::RecoveryPreparing(prep)
                if effect_matches_claimed(effect, &prep.claimed) =>
            {
                prep.pending.cancel();
                let _ = self.services.release_receiver_session(&prep.attribution);
                self.services
                    .cancel_receiver_attachment_stage(prep.claimed.claim.job().id());
                let _ =
                    self.cleanup_receiver_instance_files_checked(prep.claimed.identity.instance());
            }
            DurableReceiverRun::RecoveryPreSpawnCleanup(mut cleanup)
                if effect_matches_pre_spawn(effect, &cleanup) =>
            {
                let first_effect = matches!(
                    cleanup.cleanup_authority,
                    ReceiverCleanupAuthority::Unresolved
                );
                cleanup.cleanup_authority = ReceiverCleanupAuthority::Exact(effect.clone());
                if first_effect {
                    cleanup.defer_once = true;
                }
                self.receiver
                    .store_durable_run(DurableReceiverRun::RecoveryPreSpawnCleanup(cleanup));
            }
            DurableReceiverRun::RecoveryPreSpawnCleanup(cleanup) => self
                .receiver
                .store_durable_run(DurableReceiverRun::RecoveryPreSpawnCleanup(cleanup)),
            DurableReceiverRun::RecoveryIssued(mut issued)
                if effect_matches_recovery(effect, &issued.claimed, &issued.attribution) =>
            {
                issued.cancel();
                issued.cleanup_authority = ReceiverCleanupAuthority::Exact(effect.clone());
                self.receiver
                    .store_durable_run(DurableReceiverRun::RecoveryIssued(issued));
            }
            DurableReceiverRun::RecoverySpawned(mut spawned)
                if effect_matches_recovery(effect, &spawned.claimed, &spawned.attribution) =>
            {
                let first_effect = matches!(
                    spawned.cleanup_authority,
                    ReceiverCleanupAuthority::Unresolved
                );
                spawned.cancel();
                spawned.cleanup_authority = ReceiverCleanupAuthority::Exact(effect.clone());
                if first_effect {
                    spawned.defer_once = true;
                }
                self.receiver
                    .store_durable_run(DurableReceiverRun::RecoverySpawned(spawned));
            }
            DurableReceiverRun::Issued(mut issued)
                if effect.job_id() == issued.claimed.claim.job().id()
                    && effect.token() == issued.claimed.claim.job().token()
                    && effect.cleanup_instance() == Some(issued.attribution.instance()) =>
            {
                issued.cancel();
                self.receiver
                    .store_durable_run(DurableReceiverRun::Issued(issued));
            }
            DurableReceiverRun::LaunchCleanupPending(pending)
                if effect.job_id() == pending.claimed.claim.job().id()
                    && effect.token() == pending.claimed.claim.job().token()
                    && effect.cleanup_instance() == Some(pending.attribution.instance()) =>
            {
                self.receiver
                    .store_durable_run(DurableReceiverRun::LaunchCleanupPending(pending));
            }
            other => {
                self.cleanup_reconciled_absent(effect);
                self.receiver.store_durable_run(other);
            }
        }
    }

    fn cleanup_reconciled_absent(&mut self, effect: &ReceiverReconciliationEffect) {
        if effect.action() == ReceiverReconciliationAction::RequeuePreAcceptance {
            return;
        }
        let now = self.receiver_now_unix_ms();
        self.services.start_receiver_absent_cleanup(
            self.context.command().clone(),
            self.context.ownership(),
            effect.clone(),
            now,
        );
    }

    pub(super) fn effect_matches_active(
        &self,
        effect: &ReceiverReconciliationEffect,
        active: &ActiveReceiverRun,
    ) -> bool {
        if active.claim.job().id() != effect.job_id()
            || active.claim.job().token() != effect.token()
            || effect.cleanup_instance() != Some(active.attribution.instance())
        {
            return false;
        }
        let Some(expected_session) = effect.cleanup_session_id() else {
            return false;
        };
        active.attribution.registered_session().as_str() == expected_session
            || self
                .services
                .locked_session_for_instance(
                    active.attribution.instance(),
                    active.attribution.scope(),
                )
                .as_deref()
                == Some(expected_session)
    }

    pub(super) fn continue_receiver_cleanup(&mut self, mut pending: CleanupPendingReceiverRun) {
        if !pending.shutdown_complete {
            #[cfg(test)]
            if self
                .receiver
                .take_cleanup_failure(crate::tui::receiver::ReceiverCleanupBoundary::Shutdown)
            {
                self.defer_receiver_cleanup(pending);
                return;
            }
            match self.brain.try_shutdown_receiver_run(
                pending.active.tab_id,
                pending.effect.job_id(),
                pending.active.attribution.instance(),
            ) {
                Ok(true) => pending.shutdown_complete = true,
                Ok(false) => {
                    crate::logging::log(format!(
                        "receiver recovery cleanup incomplete job={} boundary=shutdown reason=pending",
                        pending.effect.job_id()
                    ));
                    self.defer_receiver_cleanup(pending);
                    return;
                }
                Err(_) => {
                    crate::logging::log(format!(
                        "receiver recovery cleanup incomplete job={} boundary=shutdown reason=controller-error",
                        pending.effect.job_id()
                    ));
                    self.defer_receiver_cleanup(pending);
                    return;
                }
            }
        }
        if !pending.artifacts_removed {
            #[cfg(test)]
            if self
                .receiver
                .take_cleanup_failure(crate::tui::receiver::ReceiverCleanupBoundary::Artifacts)
            {
                self.defer_receiver_cleanup(pending);
                return;
            }
            if self
                .cleanup_receiver_instance_files_checked(pending.active.attribution.instance())
                .is_err()
            {
                crate::logging::log(format!(
                    "receiver recovery cleanup incomplete job={} boundary=artifacts reason=filesystem-error",
                    pending.effect.job_id()
                ));
                self.defer_receiver_cleanup(pending);
                return;
            }
            pending.artifacts_removed = true;
        }
        if pending.effect.action() != ReceiverReconciliationAction::RequeuePreAcceptance {
            #[cfg(test)]
            if self.receiver.take_cleanup_failure(
                crate::tui::receiver::ReceiverCleanupBoundary::Acknowledgement,
            ) {
                self.defer_receiver_cleanup(pending);
                return;
            }
            let now = self.receiver_now_unix_ms();
            match self
                .services
                .acknowledge_receiver_recovery_cleanup(&pending.effect, now)
            {
                Ok(true) => {}
                Ok(false) => {
                    crate::logging::log(format!(
                        "receiver recovery cleanup incomplete job={} boundary=acknowledgement reason=stale-proof-changed",
                        pending.effect.job_id()
                    ));
                    self.defer_receiver_cleanup(pending);
                    return;
                }
                Err(_) => {
                    crate::logging::log(format!(
                        "receiver recovery cleanup incomplete job={} boundary=acknowledgement reason=store-error",
                        pending.effect.job_id()
                    ));
                    self.defer_receiver_cleanup(pending);
                    return;
                }
            }
        }
        let old_handles = self.brain.projected_handles();
        let removed = self.brain.remove_shutdown_receiver_run(
            pending.active.tab_id,
            pending.effect.job_id(),
            pending.active.attribution.instance(),
        );
        self.reconcile_brain_after_change(&old_handles);
        if removed.is_none() {
            self.defer_receiver_cleanup(pending);
        }
    }

    fn defer_receiver_cleanup(&mut self, mut pending: CleanupPendingReceiverRun) {
        super::diag::note_edge(
            &pending.effect.job_id().to_string(),
            "recovery-cleanup",
            "deferred",
        );
        pending.defer_once = true;
        self.receiver
            .store_durable_run(DurableReceiverRun::CleanupPending(pending));
    }
}

fn effect_matches_pre_spawn(
    effect: &ReceiverReconciliationEffect,
    cleanup: &crate::tui::receiver::PreSpawnRecoveryCleanup,
) -> bool {
    cleanup.claimed.claim.job().id() == effect.job_id()
        && cleanup.claimed.claim.job().token() == effect.token()
        && cleanup.attribution.as_ref().is_some_and(|attribution| {
            effect.cleanup_instance() == Some(attribution.instance())
                && effect.cleanup_session_id() == Some(attribution.registered_session().as_str())
        })
}

fn effect_matches_claimed(
    effect: &ReceiverReconciliationEffect,
    claimed: &ClaimedReceiverRun,
) -> bool {
    claimed.claim.job().id() == effect.job_id()
        && claimed.claim.job().token() == effect.token()
        && effect.cleanup_instance() == Some(claimed.identity.instance())
        && effect.cleanup_session_id().is_none()
}

pub(super) fn effect_matches_recovery(
    effect: &ReceiverReconciliationEffect,
    claimed: &ClaimedReceiverRun,
    attribution: &crate::state::ReceiverSessionAttribution,
) -> bool {
    claimed.claim.job().id() == effect.job_id()
        && claimed.claim.job().token() == effect.token()
        && effect.cleanup_instance() == Some(attribution.instance())
        && effect.cleanup_session_id() == Some(attribution.registered_session().as_str())
}
