//! Close a recovery whose controller may already have entered the transport.

use crate::state::{CancelOutcome, CancelRequest, ReceiverAttemptKind, ReceiverSessionAttribution};
use crate::tui::App;
use crate::tui::model::SessionHandle;
use crate::tui::receiver::{
    ClaimedReceiverRun, DurableReceiverRun, IssuedRecoveryRun, ReceiverCleanupAuthority,
    SpawnedRecoveryRun, SpawnedRecoveryStage,
};
use crate::tui::state::AdmissionPhase;

use super::{ReceiverCloseOutcome, recovery::effect_matches_recovery};

impl App {
    pub(super) fn close_issued_recovery(
        &mut self,
        mut issued: IssuedRecoveryRun,
        now_unix_ms: u64,
    ) -> ReceiverCloseOutcome {
        let handle = issued.handle;
        let job_id = issued.claimed.claim.job().id();
        let outcome = if issued.canceled
            && self
                .brain
                .receiver_destination_matches(handle, job_id, AdmissionPhase::Closing)
        {
            ReceiverCloseOutcome::CleanupRetrying
        } else if !self
            .brain
            .receiver_destination_matches(handle, job_id, AdmissionPhase::Starting)
        {
            ReceiverCloseOutcome::AlreadyClosed
        } else {
            match self.request_recovery_cancel(
                handle,
                &issued.claimed,
                &issued.attribution,
                issued.pid,
                now_unix_ms,
            ) {
                Ok(CancelOutcome::Canceled { cleanup }) => {
                    issued.cancel();
                    if let Some(effect) = cleanup.filter(|effect| {
                        effect_matches_recovery(effect, &issued.claimed, &issued.attribution)
                    }) {
                        issued.cleanup_authority = ReceiverCleanupAuthority::Exact(effect);
                    }
                    let _ = self.brain.admissions_mut().mark_closing(handle);
                    ReceiverCloseOutcome::CleanupRetrying
                }
                Ok(CancelOutcome::AnswerWon) => {
                    issued.cancel();
                    issued.answer_won = true;
                    let _ = self.brain.admissions_mut().mark_closing(handle);
                    ReceiverCloseOutcome::AnswerPreserved
                }
                _ => ReceiverCloseOutcome::DeferredError,
            }
        };
        self.receiver
            .store_durable_run(DurableReceiverRun::RecoveryIssued(issued));
        outcome
    }

    pub(super) fn close_spawned_recovery_tab(
        &mut self,
        mut spawned: SpawnedRecoveryRun,
        handle: SessionHandle,
        now_unix_ms: u64,
    ) -> ReceiverCloseOutcome {
        let current = spawned.handle == handle
            && match spawned.stage {
                SpawnedRecoveryStage::PostSpawnOwner(_) => self.brain.receiver_destination_matches(
                    handle,
                    spawned.claimed.claim.job().id(),
                    AdmissionPhase::Starting,
                ),
                SpawnedRecoveryStage::PostAllocationOwner(id) => {
                    self.recovery_tab_is_current(&spawned, id, AdmissionPhase::Live)
                }
                SpawnedRecoveryStage::CleanupTabbed(id) => {
                    [AdmissionPhase::Live, AdmissionPhase::Closing]
                        .into_iter()
                        .any(|phase| self.recovery_tab_is_current(&spawned, id, phase))
                }
                SpawnedRecoveryStage::CleanupDetached(_) => {
                    self.brain.receiver_destination_matches(
                        handle,
                        spawned.claimed.claim.job().id(),
                        AdmissionPhase::Closing,
                    )
                }
                SpawnedRecoveryStage::CleanupTabRemoved => false,
            };
        if !current {
            self.receiver
                .store_durable_run(DurableReceiverRun::RecoverySpawned(spawned));
            return ReceiverCloseOutcome::AlreadyClosed;
        }
        if matches!(
            spawned.stage,
            SpawnedRecoveryStage::CleanupTabbed(_) | SpawnedRecoveryStage::CleanupDetached(_)
        ) {
            return self.retry_closed_recovery(spawned);
        }
        let result = self.request_recovery_cancel(
            handle,
            &spawned.claimed,
            &spawned.attribution,
            spawned.pid,
            now_unix_ms,
        );
        let outcome = match result {
            Ok(CancelOutcome::Canceled { cleanup }) => {
                let _ = self.brain.admissions_mut().mark_closing(handle);
                spawned.cancel();
                if let Some(effect) = cleanup.filter(|effect| {
                    effect_matches_recovery(effect, &spawned.claimed, &spawned.attribution)
                }) {
                    spawned.cleanup_authority = ReceiverCleanupAuthority::Exact(effect);
                }
                if matches!(spawned.stage, SpawnedRecoveryStage::CleanupTabbed(_)) {
                    return self.retry_closed_recovery(spawned);
                }
                ReceiverCloseOutcome::CleanupRetrying
            }
            Ok(CancelOutcome::AnswerWon) => {
                let _ = self.brain.admissions_mut().mark_closing(handle);
                if let SpawnedRecoveryStage::PostAllocationOwner(tab_id) = spawned.stage {
                    let _ = self.begin_receiver_answer_cleanup(spawned.into_active(tab_id));
                    return ReceiverCloseOutcome::AnswerPreserved;
                }
                spawned.cancel();
                spawned.answer_won = true;
                ReceiverCloseOutcome::AnswerPreserved
            }
            _ => ReceiverCloseOutcome::DeferredError,
        };
        self.receiver
            .store_durable_run(DurableReceiverRun::RecoverySpawned(spawned));
        outcome
    }

    fn retry_closed_recovery(&mut self, mut spawned: SpawnedRecoveryRun) -> ReceiverCloseOutcome {
        spawned.defer_once = false;
        self.continue_spawned_receiver_recovery(spawned);
        if self.receiver.is_spawned_recovery_pending() {
            ReceiverCloseOutcome::CleanupRetrying
        } else {
            ReceiverCloseOutcome::Canceled
        }
    }

    fn request_recovery_cancel(
        &self,
        handle: SessionHandle,
        claimed: &ClaimedReceiverRun,
        attribution: &ReceiverSessionAttribution,
        pid: i32,
        now_unix_ms: u64,
    ) -> anyhow::Result<CancelOutcome> {
        let job = claimed.claim.job();
        let actual_session_id = self
            .services
            .locked_session_for_instance_checked(attribution.instance(), attribution.scope())?;
        self.services.cancel_receiver_run(&CancelRequest {
            workspace_id: self.context.workspace().id(),
            job_id: job.id(),
            token: job.token(),
            conversation_id: job.conversation_id(),
            actor: job.inbound().actor.clone(),
            channel: job.inbound().channel,
            agent_kind: attribution.scope().agent_kind(),
            attempt_kind: ReceiverAttemptKind::Recovery,
            claim_owner: claimed.claim.claim().owner().to_owned(),
            instance: Some(attribution.instance().to_owned()),
            pid,
            handle_generation: handle.generation,
            registered_session_id: Some(attribution.registered_session().as_str().to_owned()),
            actual_session_id,
            observation_revision: None,
            spawned_locally: true,
            now_unix_ms,
        })
    }
}
