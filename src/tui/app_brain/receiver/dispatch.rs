//! Durable receiver-run coordination from the application event loop.

use crate::tui::App;
use crate::tui::receiver::{ClaimedReceiverRun, DurableReceiverRun, ReceiverRunIdentity};

pub(super) const CLAIM_LIFETIME_MS: u64 = 30_000;
const DELIVERY_CLAIM_LIFETIME_MS: u64 = 60_000;
pub(super) const RETRY_DELAY_MS: u64 = 5_000;

impl App {
    /// Advance the single durable receiver consumer by one non-blocking step.
    pub(crate) fn tick_receiver(&mut self) {
        let receiver_enabled = self.receiver.is_enabled();
        if !receiver_enabled {
            self.services.cancel_receiver_absent_cleanup();
            self.services.poll_receiver_absent_cleanup();
        }
        let mut prefence_failed = false;
        // If LaunchCleanupPending is not yet durably fenced (e.g. initial fence
        // hit a transient DB error), retry fencing BEFORE reconcile_receiver_job
        // can ever evaluate 120s RequeuePreAcceptance.
        match self.receiver.take_durable_run() {
            DurableReceiverRun::LaunchCleanupPending(mut pending) => {
                if pending.fenced_session_id.is_none() {
                    let now_ms = self.receiver_now_unix_ms();
                    match self.services.fence_uncertain_ordinary_launch(
                        pending.claimed.claim.job().id(),
                        pending.claimed.claim.job().token(),
                        pending.claimed.claim.claim().owner(),
                        &pending.attribution,
                        now_ms,
                    ) {
                        Ok(session_id) => pending.fenced_session_id = session_id,
                        Err(error) => {
                            prefence_failed = true;
                            super::diag::failed("launch-cleanup-prefence", error.as_ref());
                        }
                    }
                }
                self.receiver
                    .store_durable_run(DurableReceiverRun::LaunchCleanupPending(pending));
            }
            other => self.receiver.store_durable_run(other),
        }
        if receiver_enabled {
            self.release_receiver_run_without_server();
            if !self
                .services
                .tick_receiver_start_notice(self.context.command())
            {
                self.tick_receiver_delivery();
            }
            if !prefence_failed {
                self.reconcile_receiver_job();
            }
            self.apply_receiver_restarts();
            #[cfg(test)]
            self.receiver.run_after_restart_scan_hook();
        }
        self.continue_oldest_receiver_answer_controller_cleanup();
        let run = match self.receiver.take_durable_run() {
            DurableReceiverRun::AnswerCleanupPending(active) => {
                if self.begin_receiver_answer_cleanup(active) {
                    DurableReceiverRun::Idle
                } else {
                    return;
                }
            }
            run => run,
        };
        self.continue_oldest_receiver_answer_cleanup();
        match run {
            DurableReceiverRun::Active(active) => self.tick_active_receiver_run(active),
            DurableReceiverRun::Exited(active) => self.hold_exited_receiver_run(active),
            DurableReceiverRun::AnswerCleanupPending(_) => unreachable!(),
            DurableReceiverRun::Claimed(claimed) => self.continue_claimed_receiver_run(claimed),
            DurableReceiverRun::Probing(probe) => {
                self.poll_probing_receiver_run(probe, receiver_enabled);
            }
            DurableReceiverRun::Preparing(prep) => {
                self.poll_preparing_receiver_run(prep, receiver_enabled);
            }
            DurableReceiverRun::Issued(issued) => self.poll_issued_receiver_run(issued),
            DurableReceiverRun::RecoveryClaimed(claimed)
                if receiver_enabled && self.receiver_may_start() =>
            {
                self.launch_claimed_receiver_recovery(claimed);
            }
            DurableReceiverRun::RecoveryClaimed(claimed) => {
                self.hold_claimed_receiver_recovery(claimed);
            }
            DurableReceiverRun::RecoveryProbing(probe) => {
                self.poll_probing_recovery_run(probe, receiver_enabled);
            }
            DurableReceiverRun::RecoveryPreparing(prep) => {
                self.poll_preparing_recovery_run(prep, receiver_enabled);
            }
            DurableReceiverRun::RecoveryIssued(issued) => self.poll_issued_recovery_run(issued),
            DurableReceiverRun::RecoveryPreSpawnCleanup(cleanup) => {
                super::recovery_launch::pre_spawn_cleanup::continue_recovery_pre_spawn_cleanup(
                    &mut self.receiver,
                    &self.services,
                    cleanup,
                );
            }
            DurableReceiverRun::RecoverySpawned(spawned) => {
                self.continue_spawned_receiver_recovery(spawned);
            }
            DurableReceiverRun::CleanupPending(mut pending) => {
                if pending.defer_once {
                    pending.defer_once = false;
                    self.receiver
                        .store_durable_run(DurableReceiverRun::CleanupPending(pending));
                } else {
                    self.continue_receiver_cleanup(pending);
                }
            }
            DurableReceiverRun::LaunchCleanupPending(mut pending) => {
                if pending.defer_once {
                    pending.defer_once = false;
                    self.receiver
                        .store_durable_run(DurableReceiverRun::LaunchCleanupPending(pending));
                } else {
                    self.continue_launch_cleanup_pending(pending);
                }
            }
            DurableReceiverRun::Idle if receiver_enabled && self.receiver_may_start() => {
                if !self.claim_receiver_recovery_run() {
                    self.claim_receiver_run();
                }
            }
            DurableReceiverRun::Idle => {}
        }
        if receiver_enabled {
            let now = self.receiver_now_unix_ms();
            self.services.reconcile_receiver_delivery_state(now);
        }
    }

    fn tick_receiver_delivery(&mut self) {
        let now = self.receiver_now_unix_ms();
        let owner = format!("{}:response-delivery", self.brain.instance());
        self.services.tick_receiver_delivery(
            self.context.command(),
            &owner,
            now,
            now.saturating_add(DELIVERY_CLAIM_LIFETIME_MS),
        );
    }

    pub(super) fn claim_receiver_run(&mut self) {
        if !self.brain.receiver_run_observations().is_empty() {
            super::diag::note_edge("dispatch-claim", "dispatch", "orphaned-tab-block");
            return;
        }
        super::diag::clear("dispatch-claim");
        let identity = ReceiverRunIdentity::new(self.brain.instance());
        let now = self.receiver_now_unix_ms();
        match self.services.claim_receiver_run(
            identity.instance(),
            now,
            now.saturating_add(CLAIM_LIFETIME_MS),
        ) {
            Ok(Some(claim)) => {
                self.continue_claimed_receiver_run(ClaimedReceiverRun {
                    claim,
                    identity,
                    freshness_ready: false,
                });
            }
            Ok(None) => {}
            Err(error) => crate::logging::log(format!("durable receiver claim failed: {error:#}")),
        }
    }

    fn continue_claimed_receiver_run(&mut self, mut claimed: ClaimedReceiverRun) {
        let now = self.receiver_now_unix_ms();
        // A run that may not start is held, which writes far less often. A lost
        // claim goes on to the renewal, which drops the run.
        let waits = !self.receiver.is_enabled() || !self.receiver_may_start();
        let renewal = if waits && self.hold_receiver_launch(&claimed) {
            Ok(true)
        } else {
            self.services.renew_receiver_claim(
                claimed.claim.job().id(),
                claimed.claim.claim().owner(),
                now,
                now.saturating_add(CLAIM_LIFETIME_MS),
            )
        };
        match renewal {
            Ok(true) => {}
            Ok(false) => {
                super::diag::note("dispatch", "claim-renewal-lost");
                self.services
                    .cancel_receiver_attachment_stage(claimed.claim.job().id());
                return;
            }
            Err(error) => {
                crate::logging::log(format!("receiver pending claim renewal failed: {error:#}"));
                self.receiver
                    .store_durable_run(DurableReceiverRun::Claimed(claimed));
                return;
            }
        }
        if !claimed.freshness_ready {
            if self.execute_receiver_freshness_effect(claimed.claim.job().id())
                == crate::tui::receiver::ReceiverEffectOutcome::FreshnessPending
            {
                super::diag::note_edge(
                    &claimed.claim.job().id().to_string(),
                    "dispatch",
                    "freshness-pending",
                );
                self.receiver
                    .store_durable_run(DurableReceiverRun::Claimed(claimed));
                return;
            }
            super::diag::clear(&claimed.claim.job().id().to_string());
            claimed.freshness_ready = true;
        }
        if crate::server::receiver::parse_control_command(&claimed.claim.job().inbound().prompt)
            == Some(crate::server::receiver::ControlCommand::NewSession)
        {
            self.complete_receiver_new_session(claimed);
            return;
        }
        if !self.receiver.is_enabled() || !self.receiver_may_start() {
            let reason = if self.receiver.is_enabled() {
                "ownership-record-lost"
            } else {
                "receiver-disabled"
            };
            super::diag::note_edge("dispatch-enabled", "dispatch", reason);
            self.services
                .cancel_receiver_attachment_stage(claimed.claim.job().id());
            self.receiver
                .store_durable_run(DurableReceiverRun::Claimed(claimed));
            return;
        }
        self.stage_claimed_receiver_run(claimed);
    }

    fn hold_claimed_receiver_recovery(&mut self, claimed: ClaimedReceiverRun) {
        if self.hold_receiver_launch(&claimed) {
            self.receiver
                .store_durable_run(DurableReceiverRun::RecoveryClaimed(claimed));
        } else {
            super::diag::note("dispatch", "recovery-hold-lost");
        }
    }

    fn continue_launch_cleanup_pending(
        &mut self,
        mut pending: crate::tui::receiver::LaunchCleanupPendingReceiverRun,
    ) {
        let now_ms = self.receiver_now_unix_ms();
        if !pending.shutdown_complete {
            let shutdown_ok = pending.controller.shutdown_interactive() == Ok(true)
                && !pending.controller.has_pending_cleanup();
            if !shutdown_ok {
                if pending.fenced_session_id.is_none() {
                    match self.services.fence_uncertain_ordinary_launch(
                        pending.claimed.claim.job().id(),
                        pending.claimed.claim.job().token(),
                        pending.claimed.claim.claim().owner(),
                        &pending.attribution,
                        now_ms,
                    ) {
                        Ok(session_id) => pending.fenced_session_id = session_id,
                        Err(error) => super::diag::failed("launch-cleanup-fence", error.as_ref()),
                    }
                }
                pending.defer_once = true;
                self.receiver
                    .store_durable_run(DurableReceiverRun::LaunchCleanupPending(pending));
                return;
            }
            pending.shutdown_complete = true;
        }
        if pending.fenced_session_id.is_none() {
            match self.services.fence_uncertain_ordinary_launch(
                pending.claimed.claim.job().id(),
                pending.claimed.claim.job().token(),
                pending.claimed.claim.claim().owner(),
                &pending.attribution,
                now_ms,
            ) {
                Ok(session_id) => pending.fenced_session_id = session_id,
                Err(error) => super::diag::failed("launch-cleanup-fence", error.as_ref()),
            }
        }
        if !pending.artifacts_removed {
            if self
                .cleanup_receiver_instance_files_checked(pending.attribution.instance())
                .is_err()
            {
                pending.defer_once = true;
                self.receiver
                    .store_durable_run(DurableReceiverRun::LaunchCleanupPending(pending));
                return;
            }
            pending.artifacts_removed = true;
        }
        let fenced_session = pending
            .fenced_session_id
            .as_deref()
            .unwrap_or_else(|| pending.attribution.registered_session().as_str());
        let acknowledged = match self.services.acknowledge_receiver_cleanup_by_ids(
            pending.claimed.claim.job().id(),
            pending.claimed.claim.job().token(),
            pending.attribution.instance(),
            fenced_session,
            now_ms,
        ) {
            Ok(done) => done,
            Err(error) => {
                super::diag::failed("launch-cleanup-ack", error.as_ref());
                pending.defer_once = true;
                self.receiver
                    .store_durable_run(DurableReceiverRun::LaunchCleanupPending(pending));
                return;
            }
        };
        if acknowledged {
            return;
        }
        match self.services.terminalize_uncertain_receiver_launch(
            pending.claimed.claim.job().id(),
            pending.claimed.claim.job().token(),
            pending.claimed.claim.claim().owner(),
            Some(&pending.attribution),
            now_ms,
        ) {
            Ok(true) => {}
            Ok(false) => {
                // Guard fallback release: NEVER delete the registration if the
                // job is still cleanup-fenced to this instance (prevents wedge).
                match self.services.receiver_run_retains_cleanup_authority(
                    pending.claimed.claim.job().id(),
                    pending.claimed.claim.job().token(),
                    pending.attribution.instance(),
                ) {
                    Ok(false) => {
                        if let Err(error) =
                            self.services.release_receiver_session(&pending.attribution)
                        {
                            super::diag::failed("launch-cleanup-fallback-release", error.as_ref());
                            pending.defer_once = true;
                            self.receiver.store_durable_run(
                                DurableReceiverRun::LaunchCleanupPending(pending),
                            );
                        }
                    }
                    Ok(true) => {
                        super::diag::note("launch-cleanup", "still-fenced-retaining");
                        pending.defer_once = true;
                        self.receiver
                            .store_durable_run(DurableReceiverRun::LaunchCleanupPending(pending));
                    }
                    Err(error) => {
                        super::diag::failed("launch-cleanup-authority", error.as_ref());
                        pending.defer_once = true;
                        self.receiver
                            .store_durable_run(DurableReceiverRun::LaunchCleanupPending(pending));
                    }
                }
            }
            Err(error) => {
                super::diag::failed("launch-cleanup-terminalize", error.as_ref());
                pending.defer_once = true;
                self.receiver
                    .store_durable_run(DurableReceiverRun::LaunchCleanupPending(pending));
            }
        }
    }

    pub(super) fn receiver_now_unix_ms(&self) -> u64 {
        u64::try_from(self.services.utc_now().timestamp_millis()).unwrap_or(0)
    }
}
