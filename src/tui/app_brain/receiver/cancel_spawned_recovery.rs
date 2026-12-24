//! Explicit Close of a visible receiver tab whose durable run is still
//! `RecoverySpawned`. The exact spawned attempt decides the outcome (D39).

use crate::state::{CancelOutcome, CancelRequest, ReceiverAttemptKind};
use crate::tui::App;
use crate::tui::model::{BrainTab, SessionHandle, SessionTabId};
use crate::tui::receiver::attachments::PreparedReceiverAttachments;
use crate::tui::receiver::{
    ActiveReceiverRun, CleanupPendingReceiverRun, DurableReceiverRun, SpawnedRecoveryRun,
    SpawnedRecoveryStage,
};

use super::ReceiverCloseOutcome;

impl App {
    /// Resolve Close against a `RecoverySpawned` run. A tab held by the
    /// post-allocation owner check cancels its exact attempt. A tab in tabbed
    /// cleanup has already lost its job, so Close retries the fenced shutdown.
    pub(super) fn close_spawned_recovery_tab(
        &mut self,
        spawned: SpawnedRecoveryRun,
        handle: SessionHandle,
        now_unix_ms: u64,
    ) -> ReceiverCloseOutcome {
        let Some(tab_id) =
            visible_tab(&spawned.stage).filter(|tab_id| BrainTab::Session(*tab_id) == handle.tab)
        else {
            self.receiver
                .store_durable_run(DurableReceiverRun::RecoverySpawned(spawned));
            return ReceiverCloseOutcome::AlreadyClosed;
        };
        if matches!(spawned.stage, SpawnedRecoveryStage::CleanupTabbed(_)) {
            self.continue_spawned_recovery_cleanup(spawned);
            return if self.receiver.is_spawned_recovery_pending() {
                ReceiverCloseOutcome::CleanupRetrying
            } else {
                ReceiverCloseOutcome::Canceled
            };
        }
        self.cancel_spawned_recovery_attempt(spawned, tab_id, handle, now_unix_ms)
    }

    fn cancel_spawned_recovery_attempt(
        &mut self,
        spawned: SpawnedRecoveryRun,
        tab_id: SessionTabId,
        handle: SessionHandle,
        now_unix_ms: u64,
    ) -> ReceiverCloseOutcome {
        let _ = self.brain.admissions_mut().mark_closing(handle);
        let Ok(actual_session_id) = self.services.locked_session_for_instance_checked(
            spawned.attribution.instance(),
            spawned.attribution.scope(),
        ) else {
            return self.restore_spawned_recovery(
                spawned,
                handle,
                ReceiverCloseOutcome::DeferredError,
            );
        };
        let request = CancelRequest {
            workspace_id: self.context.workspace().id(),
            job_id: spawned.claimed.claim.job().id(),
            token: spawned.claimed.claim.job().token(),
            conversation_id: spawned.claimed.claim.job().conversation_id(),
            actor: spawned.claimed.claim.job().inbound().actor.clone(),
            channel: spawned.claimed.claim.job().inbound().channel,
            agent_kind: spawned.attribution.scope().agent_kind(),
            attempt_kind: ReceiverAttemptKind::Recovery,
            claim_owner: spawned.claimed.claim.claim().owner().to_owned(),
            instance: Some(spawned.attribution.instance().to_owned()),
            pid: spawned.pid,
            handle_generation: handle.generation,
            registered_session_id: Some(
                spawned.attribution.registered_session().as_str().to_owned(),
            ),
            actual_session_id,
            observation_revision: None,
            spawned_locally: true,
            now_unix_ms,
        };
        match self.services.cancel_receiver_run(&request) {
            Ok(CancelOutcome::Canceled {
                cleanup: Some(effect),
            }) => {
                let pending = CleanupPendingReceiverRun {
                    active: into_active(spawned, tab_id),
                    effect,
                    shutdown_complete: false,
                    artifacts_removed: false,
                    defer_once: false,
                };
                self.continue_receiver_cleanup(pending);
                if self.receiver.is_cleanup_pending() {
                    ReceiverCloseOutcome::CleanupRetrying
                } else {
                    ReceiverCloseOutcome::Canceled
                }
            }
            Ok(CancelOutcome::Canceled { cleanup: None }) => {
                let active = into_active(spawned, tab_id);
                let old_handles = self.brain.projected_handles();
                let _ = self.brain.remove_receiver_run(tab_id);
                self.reconcile_brain_after_change(&old_handles);
                self.cleanup_receiver_instance_files(active.attribution.instance());
                ReceiverCloseOutcome::Canceled
            }
            Ok(CancelOutcome::AnswerWon) => {
                let _ = self.begin_receiver_answer_cleanup(into_active(spawned, tab_id));
                ReceiverCloseOutcome::AnswerPreserved
            }
            // A stale or terminal attempt keeps its live tab and child, so the
            // owner check decides later. Close must not report AlreadyClosed for
            // a tab that is still alive.
            Ok(
                CancelOutcome::AlreadyTerminal | CancelOutcome::Stale | CancelOutcome::Reobserve,
            )
            | Err(_) => {
                self.restore_spawned_recovery(spawned, handle, ReceiverCloseOutcome::DeferredError)
            }
        }
    }

    fn restore_spawned_recovery(
        &mut self,
        spawned: SpawnedRecoveryRun,
        handle: SessionHandle,
        outcome: ReceiverCloseOutcome,
    ) -> ReceiverCloseOutcome {
        let _ = self.brain.admissions_mut().mark_live(handle);
        self.receiver
            .store_durable_run(DurableReceiverRun::RecoverySpawned(spawned));
        outcome
    }
}

/// The tab a spawned run keeps on screen. Before allocation and after removal
/// there is none.
fn visible_tab(stage: &SpawnedRecoveryStage) -> Option<SessionTabId> {
    match stage {
        SpawnedRecoveryStage::PostAllocationOwner(tab_id)
        | SpawnedRecoveryStage::CleanupTabbed(tab_id) => Some(*tab_id),
        SpawnedRecoveryStage::PostSpawnOwner(_)
        | SpawnedRecoveryStage::CleanupDetached(_)
        | SpawnedRecoveryStage::CleanupTabRemoved => None,
    }
}

fn into_active(spawned: SpawnedRecoveryRun, tab_id: SessionTabId) -> ActiveReceiverRun {
    ActiveReceiverRun {
        claim: spawned.claimed.claim,
        attribution: spawned.attribution,
        tab_id,
        _attachments: PreparedReceiverAttachments::empty(),
    }
}
