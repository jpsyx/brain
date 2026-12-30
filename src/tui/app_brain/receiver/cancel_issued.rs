//! Close can win the durable race while the worker still owns the transport.

use super::ReceiverCloseOutcome;
use crate::state::{CancelOutcome, CancelRequest};
use crate::tui::App;
use crate::tui::receiver::{DurableReceiverRun, IssuedReceiverRun};
use crate::tui::state::AdmissionPhase;

impl App {
    pub(super) fn close_issued_receiver(
        &mut self,
        mut issued: IssuedReceiverRun,
        pid: i32,
        now_unix_ms: u64,
    ) -> ReceiverCloseOutcome {
        let handle = issued.handle;
        let job = issued.claimed.claim.job();
        let outcome = if issued.canceled
            && self
                .brain
                .receiver_destination_matches(handle, job.id(), AdmissionPhase::Closing)
        {
            ReceiverCloseOutcome::CleanupRetrying
        } else if !self.brain.receiver_destination_matches(
            handle,
            job.id(),
            AdmissionPhase::Starting,
        ) {
            ReceiverCloseOutcome::AlreadyClosed
        } else {
            let request = CancelRequest {
                workspace_id: self.context.workspace().id(),
                job_id: job.id(),
                token: job.token(),
                conversation_id: job.conversation_id(),
                actor: job.inbound().actor.clone(),
                channel: job.inbound().channel,
                agent_kind: issued.attribution.scope().agent_kind(),
                attempt_kind: job.attempt_kind(),
                claim_owner: issued.claimed.claim.claim().owner().to_owned(),
                instance: Some(issued.attribution.instance().to_owned()),
                pid,
                handle_generation: handle.generation,
                registered_session_id: Some(
                    issued.attribution.registered_session().as_str().to_owned(),
                ),
                actual_session_id: None,
                observation_revision: None,
                spawned_locally: true,
                now_unix_ms,
            };
            match self.services.cancel_receiver_run(&request) {
                Ok(
                    CancelOutcome::Reobserve
                    | CancelOutcome::Stale
                    | CancelOutcome::AlreadyTerminal,
                )
                | Err(_) => ReceiverCloseOutcome::DeferredError,
                Ok(result) => {
                    issued.cancel();
                    let _ = self.brain.admissions_mut().mark_closing(handle);
                    if matches!(result, CancelOutcome::AnswerWon) {
                        ReceiverCloseOutcome::AnswerPreserved
                    } else {
                        ReceiverCloseOutcome::CleanupRetrying
                    }
                }
            }
        };
        self.receiver
            .store_durable_run(DurableReceiverRun::Issued(issued));
        outcome
    }
}
