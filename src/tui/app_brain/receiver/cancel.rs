//! Explicit receiver Close resolved against every durable receiver phase and
//! cleanup owner.

use crate::state::{CancelOutcome, CancelRequest, ReceiverAttemptKind};
use crate::tui::App;
use crate::tui::model::{BrainTab, SessionHandle};
use crate::tui::receiver::{
    ActiveReceiverRun, CleanupPendingReceiverRun, DurableReceiverRun,
};

/// Outcome of an explicit user Close targeting one admitted receiver handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReceiverCloseOutcome {
    Canceled,
    AnswerPreserved,
    AlreadyClosed,
    CleanupRetrying,
    DeferredError,
}

impl App {
    /// Resolve an explicit user Close against the exact admitted receiver
    /// `handle` and current durable run phase. Never mutates unrelated or
    /// non-visible queued/claimed work and restores the run on every nonterminal
    /// path.
    pub(crate) fn close_receiver_tab(&mut self, handle: SessionHandle) -> ReceiverCloseOutcome {
        let now_unix_ms = self.receiver_now_unix_ms();
        let pid = i32::try_from(std::process::id()).unwrap_or(0);
        let run = self.receiver.take_durable_run();
        match run {
            DurableReceiverRun::Probing(probe) if probe.handle == handle => {
                let request = CancelRequest {
                    workspace_id: self.context.workspace().id(),
                    job_id: probe.claimed.claim.job().id(),
                    token: probe.claimed.claim.job().token(),
                    conversation_id: probe.claimed.claim.job().conversation_id(),
                    actor: probe.claimed.claim.job().inbound().actor.clone(),
                    channel: probe.claimed.claim.job().inbound().channel,
                    agent_kind: self.context.agent_kind(),
                    attempt_kind: probe.claimed.claim.job().attempt_kind(),
                    claim_owner: probe.claimed.claim.claim().owner().to_owned(),
                    instance: Some(probe.claimed.identity.instance().to_owned()),
                    pid,
                    handle_generation: handle.generation,
                    registered_session_id: None,
                    actual_session_id: None,
                    observation_revision: None,
                    spawned_locally: false,
                    now_unix_ms,
                };
                match self.services.cancel_receiver_run(&request) {
                    Ok(CancelOutcome::Canceled { .. }) => {
                        probe.pending.cancel();
                        self.retire_unattached_receiver_admission(handle);
                        ReceiverCloseOutcome::Canceled
                    }
                    Ok(CancelOutcome::AnswerWon) => {
                        probe.pending.cancel();
                        self.retire_unattached_receiver_admission(handle);
                        ReceiverCloseOutcome::AnswerPreserved
                    }
                    Ok(CancelOutcome::AlreadyTerminal | CancelOutcome::Stale) => {
                        probe.pending.cancel();
                        self.retire_unattached_receiver_admission(handle);
                        ReceiverCloseOutcome::AlreadyClosed
                    }
                    Ok(CancelOutcome::Reobserve) | Err(_) => {
                        self.receiver
                            .store_durable_run(DurableReceiverRun::Probing(probe));
                        ReceiverCloseOutcome::DeferredError
                    }
                }
            }
            DurableReceiverRun::Preparing(prep) if prep.handle == handle => {
                let request = CancelRequest {
                    workspace_id: self.context.workspace().id(),
                    job_id: prep.claimed.claim.job().id(),
                    token: prep.claimed.claim.job().token(),
                    conversation_id: prep.claimed.claim.job().conversation_id(),
                    actor: prep.claimed.claim.job().inbound().actor.clone(),
                    channel: prep.claimed.claim.job().inbound().channel,
                    agent_kind: self.context.agent_kind(),
                    attempt_kind: prep.claimed.claim.job().attempt_kind(),
                    claim_owner: prep.claimed.claim.claim().owner().to_owned(),
                    instance: Some(prep.attribution.instance().to_owned()),
                    pid,
                    handle_generation: handle.generation,
                    registered_session_id: Some(
                        prep.attribution.registered_session().as_str().to_owned(),
                    ),
                    actual_session_id: None,
                    observation_revision: None,
                    spawned_locally: false,
                    now_unix_ms,
                };
                match self.services.cancel_receiver_run(&request) {
                    Ok(CancelOutcome::Canceled { .. }) => {
                        prep.pending.cancel();
                        self.retire_unattached_receiver_admission(handle);
                        ReceiverCloseOutcome::Canceled
                    }
                    Ok(CancelOutcome::AnswerWon) => {
                        prep.pending.cancel();
                        let _ = self.services.release_receiver_session(&prep.attribution);
                        self.retire_unattached_receiver_admission(handle);
                        ReceiverCloseOutcome::AnswerPreserved
                    }
                    Ok(CancelOutcome::AlreadyTerminal | CancelOutcome::Stale) => {
                        prep.pending.cancel();
                        let _ = self.services.release_receiver_session(&prep.attribution);
                        self.retire_unattached_receiver_admission(handle);
                        ReceiverCloseOutcome::AlreadyClosed
                    }
                    Ok(CancelOutcome::Reobserve) | Err(_) => {
                        self.receiver
                            .store_durable_run(DurableReceiverRun::Preparing(prep));
                        ReceiverCloseOutcome::DeferredError
                    }
                }
            }
            DurableReceiverRun::Issued(issued) if issued.handle == handle => {
                self.close_issued_receiver(issued, pid, now_unix_ms)
            }
            DurableReceiverRun::RecoveryIssued(issued) if issued.handle == handle => {
                self.close_issued_recovery(issued, now_unix_ms)
            }
            DurableReceiverRun::RecoveryProbing(probe) if probe.handle == handle => {
                let request = CancelRequest {
                    workspace_id: self.context.workspace().id(),
                    job_id: probe.claimed.claim.job().id(),
                    token: probe.claimed.claim.job().token(),
                    conversation_id: probe.claimed.claim.job().conversation_id(),
                    actor: probe.claimed.claim.job().inbound().actor.clone(),
                    channel: probe.claimed.claim.job().inbound().channel,
                    agent_kind: probe.kind,
                    attempt_kind: ReceiverAttemptKind::Recovery,
                    claim_owner: probe.claimed.claim.claim().owner().to_owned(),
                    instance: Some(probe.claimed.identity.instance().to_owned()),
                    pid,
                    handle_generation: handle.generation,
                    registered_session_id: None,
                    actual_session_id: None,
                    observation_revision: None,
                    spawned_locally: false,
                    now_unix_ms,
                };
                match self.services.cancel_receiver_run(&request) {
                    Ok(CancelOutcome::Canceled { .. }) => {
                        probe.pending.cancel();
                        self.retire_unattached_receiver_admission(handle);
                        ReceiverCloseOutcome::Canceled
                    }
                    Ok(CancelOutcome::AnswerWon) => {
                        probe.pending.cancel();
                        self.retire_unattached_receiver_admission(handle);
                        ReceiverCloseOutcome::AnswerPreserved
                    }
                    Ok(CancelOutcome::AlreadyTerminal | CancelOutcome::Stale) => {
                        probe.pending.cancel();
                        self.retire_unattached_receiver_admission(handle);
                        ReceiverCloseOutcome::AlreadyClosed
                    }
                    Ok(CancelOutcome::Reobserve) | Err(_) => {
                        self.receiver
                            .store_durable_run(DurableReceiverRun::RecoveryProbing(probe));
                        ReceiverCloseOutcome::DeferredError
                    }
                }
            }
            DurableReceiverRun::RecoveryPreparing(prep) if prep.handle == handle => {
                let request = CancelRequest {
                    workspace_id: self.context.workspace().id(),
                    job_id: prep.claimed.claim.job().id(),
                    token: prep.claimed.claim.job().token(),
                    conversation_id: prep.claimed.claim.job().conversation_id(),
                    actor: prep.claimed.claim.job().inbound().actor.clone(),
                    channel: prep.claimed.claim.job().inbound().channel,
                    agent_kind: prep.attribution.scope().agent_kind(),
                    attempt_kind: ReceiverAttemptKind::Recovery,
                    claim_owner: prep.claimed.claim.claim().owner().to_owned(),
                    instance: Some(prep.attribution.instance().to_owned()),
                    pid: prep.pid,
                    handle_generation: handle.generation,
                    registered_session_id: Some(
                        prep.attribution.registered_session().as_str().to_owned(),
                    ),
                    actual_session_id: None,
                    observation_revision: None,
                    spawned_locally: false,
                    now_unix_ms,
                };
                match self.services.cancel_receiver_run(&request) {
                    Ok(CancelOutcome::Canceled { .. }) => {
                        prep.pending.cancel();
                        self.retire_unattached_receiver_admission(handle);
                        ReceiverCloseOutcome::Canceled
                    }
                    Ok(CancelOutcome::AnswerWon) => {
                        prep.pending.cancel();
                        let _ = self.services.release_receiver_session(&prep.attribution);
                        self.retire_unattached_receiver_admission(handle);
                        ReceiverCloseOutcome::AnswerPreserved
                    }
                    Ok(CancelOutcome::AlreadyTerminal | CancelOutcome::Stale) => {
                        prep.pending.cancel();
                        let _ = self.services.release_receiver_session(&prep.attribution);
                        self.retire_unattached_receiver_admission(handle);
                        ReceiverCloseOutcome::AlreadyClosed
                    }
                    Ok(CancelOutcome::Reobserve) | Err(_) => {
                        self.receiver
                            .store_durable_run(DurableReceiverRun::RecoveryPreparing(prep));
                        ReceiverCloseOutcome::DeferredError
                    }
                }
            }
            DurableReceiverRun::Active(active)
                if BrainTab::Session(active.tab_id) == handle.tab =>
            {
                self.cancel_spawned_active_receiver(active, handle, pid, now_unix_ms, false)
            }
            DurableReceiverRun::Exited(active)
                if BrainTab::Session(active.tab_id) == handle.tab =>
            {
                self.cancel_spawned_active_receiver(active, handle, pid, now_unix_ms, true)
            }
            DurableReceiverRun::AnswerCleanupPending(active)
                if BrainTab::Session(active.tab_id) == handle.tab =>
            {
                let _ = self.begin_receiver_answer_cleanup(active);
                ReceiverCloseOutcome::AnswerPreserved
            }
            DurableReceiverRun::CleanupPending(pending)
                if BrainTab::Session(pending.active.tab_id) == handle.tab =>
            {
                self.continue_receiver_cleanup(pending);
                if self.receiver.is_cleanup_pending() {
                    ReceiverCloseOutcome::CleanupRetrying
                } else {
                    ReceiverCloseOutcome::Canceled
                }
            }
            DurableReceiverRun::RecoverySpawned(spawned) => {
                self.close_spawned_recovery_tab(spawned, handle, now_unix_ms)
            }
            other => {
                self.receiver.store_durable_run(other);
                ReceiverCloseOutcome::AlreadyClosed
            }
        }
    }

    fn cancel_spawned_active_receiver(
        &mut self,
        active: ActiveReceiverRun,
        handle: SessionHandle,
        pid: i32,
        now_unix_ms: u64,
        was_exited: bool,
    ) -> ReceiverCloseOutcome {
        let _ = self.brain.admissions_mut().mark_closing(handle);
        let Ok(actual_session_id) = self.services.locked_session_for_instance_checked(
            active.attribution.instance(),
            active.attribution.scope(),
        ) else {
            let _ = self.brain.admissions_mut().mark_live(handle);
            let restored = if was_exited {
                DurableReceiverRun::Exited(active)
            } else {
                DurableReceiverRun::Active(active)
            };
            self.receiver.store_durable_run(restored);
            return ReceiverCloseOutcome::DeferredError;
        };
        let request = CancelRequest {
            workspace_id: self.context.workspace().id(),
            job_id: active.claim.job().id(),
            token: active.claim.job().token(),
            conversation_id: active.claim.job().conversation_id(),
            actor: active.claim.job().inbound().actor.clone(),
            channel: active.claim.job().inbound().channel,
            agent_kind: active.attribution.scope().agent_kind(),
            attempt_kind: active.claim.job().attempt_kind(),
            claim_owner: active.claim.claim().owner().to_owned(),
            instance: Some(active.attribution.instance().to_owned()),
            pid,
            handle_generation: handle.generation,
            registered_session_id: Some(
                active.attribution.registered_session().as_str().to_owned(),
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
                    active,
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
                let old_handles = self.brain.projected_handles();
                let _ = self.brain.remove_receiver_run(active.tab_id);
                self.reconcile_brain_after_change(&old_handles);
                self.cleanup_receiver_instance_files(active.attribution.instance());
                ReceiverCloseOutcome::Canceled
            }
            Ok(CancelOutcome::AnswerWon) => {
                let _ = self.begin_receiver_answer_cleanup(active);
                ReceiverCloseOutcome::AnswerPreserved
            }
            // A stale or terminal attempt keeps its retained tab, so the run
            // stays owned and the owner check decides later. Close must not report
            // AlreadyClosed for a tab that is still alive.
            Ok(
                CancelOutcome::AlreadyTerminal | CancelOutcome::Stale | CancelOutcome::Reobserve,
            )
            | Err(_) => {
                let _ = self.brain.admissions_mut().mark_live(handle);
                let restored = if was_exited {
                    DurableReceiverRun::Exited(active)
                } else {
                    DurableReceiverRun::Active(active)
                };
                self.receiver.store_durable_run(restored);
                ReceiverCloseOutcome::DeferredError
            }
        }
    }
}
