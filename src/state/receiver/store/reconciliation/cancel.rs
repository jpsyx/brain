//! Atomic single-transaction explicit cancellation for one unanswered receiver
//! job, freezing the terminal envelope and optional cleanup fence.

use anyhow::Result;
use rusqlite::OptionalExtension as _;

use super::super::load::load_receiver_job;
use super::super::terminal_intent::{ExistingTerminalIntent, inspect_terminal_intents};
use super::super::{response_intent, to_i64, validated_owner};
use super::support::{EXACT_SNAPSHOT_SQL, candidate_for_job, release_registration};
use crate::state::{
    CANCELED_NOTICE_BODY, CancelOutcome, CancelRequest, Db, ReceiverDeliveryRenderError,
    ReceiverDeliveryState, ReceiverJobState, ReceiverReconciliationAction,
    ReceiverReconciliationEffect, ReceiverReconciliationReason, ReceiverResponseKind,
};

impl Db {
    /// Atomically decide explicit cancellation versus an already-committed
    /// final answer or terminal state in one `IMMEDIATE` transaction.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid timestamps, corrupt mixed delivery rows, or
    /// database failures.
    pub fn cancel_receiver_run(&self, request: &CancelRequest) -> Result<CancelOutcome> {
        if request.workspace_id.to_string() != self.workspace_id {
            return Ok(CancelOutcome::Stale);
        }
        let owner = validated_owner(&request.claim_owner)?;
        let now = to_i64(request.now_unix_ms, "receiver cancellation time")?;

        let transaction = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;

        let Some(job) = load_receiver_job(&transaction, &self.workspace_id, request.job_id)? else {
            return Ok(CancelOutcome::Stale);
        };
        if job.token() != request.token
            || job.conversation_id() != request.conversation_id
            || job.inbound().channel != request.channel
        {
            return Ok(CancelOutcome::Stale);
        }

        // Cross-kind terminal delivery guard: committed final-answer always
        // outranks cancellation, and an existing unavailable-notice is idempotent.
        match inspect_terminal_intents(&transaction, request.job_id, request.token)? {
            ExistingTerminalIntent::FinalAnswer => return Ok(CancelOutcome::AnswerWon),
            ExistingTerminalIntent::UnavailableNotice => return Ok(CancelOutcome::AlreadyTerminal),
            ExistingTerminalIntent::None => {}
        }

        match job.state() {
            ReceiverJobState::AnswerReady
            | ReceiverJobState::Delivering
            | ReceiverJobState::Done => {
                if job.completed_at_unix_ms().is_some() {
                    return Ok(CancelOutcome::AnswerWon);
                }
                return Ok(CancelOutcome::AlreadyTerminal);
            }
            ReceiverJobState::Failed => return Ok(CancelOutcome::AlreadyTerminal),
            ReceiverJobState::Queued | ReceiverJobState::Retrying => {
                return Ok(CancelOutcome::Stale);
            }
            ReceiverJobState::Claimed
            | ReceiverJobState::Launching
            | ReceiverJobState::Launched
            | ReceiverJobState::Accepted
            | ReceiverJobState::Processing => {}
        }

        let Some(candidate) = candidate_for_job(&transaction, &self.workspace_id, request.job_id)?
        else {
            return Ok(CancelOutcome::Stale);
        };
        if candidate.owner.as_deref() != Some(owner)
            || job.attempt_kind() != request.attempt_kind
        {
            return Ok(CancelOutcome::Stale);
        }
        if candidate
            .claim_expires_at_unix_ms
            .is_none_or(|expires| expires <= now)
        {
            return Ok(CancelOutcome::Stale);
        }
        if job
            .absolute_work_expires_at_unix_ms()
            .is_some_and(|expiry| request.now_unix_ms >= expiry)
        {
            return Ok(CancelOutcome::Stale);
        }
        if let Some(expected_rev) = request.observation_revision
            && job.observation_revision() > expected_rev
        {
            return Ok(CancelOutcome::Reobserve);
        }

        let cleanup_required = request.spawned_locally
            || job.observation_instance().is_some()
            || job.recovery_cleanup_instance().is_some();

        let cleanup_instance = job
            .recovery_cleanup_instance()
            .map(str::to_owned)
            .or_else(|| job.observation_instance().map(str::to_owned))
            .or_else(|| request.instance.clone());
        let live_locked_session_id: Option<String> = if cleanup_required
            && let Some(instance) = cleanup_instance.as_deref()
        {
            transaction
                .query_row(
                    "SELECT agent_session_id FROM brain_sessions
                     WHERE workspace_id = ?1 AND agent_kind = ?2 AND actor_id = ?3
                       AND channel = ?4 AND brain_instance_id = ?5 AND locked_pid IS NOT NULL
                       AND COALESCE(source, '') != 'fork'
                     ORDER BY last_active_at DESC LIMIT 1",
                    rusqlite::params![
                        self.workspace_id,
                        request.agent_kind.as_str(),
                        request.actor.user_id().as_str(),
                        request.actor.channel().as_str(),
                        instance,
                    ],
                    |row| row.get(0),
                )
                .optional()?
        } else {
            None
        };
        let cleanup_session_id = live_locked_session_id
            .or_else(|| request.actual_session_id.clone())
            .or_else(|| job.recovery_cleanup_session_id().map(str::to_owned))
            .or_else(|| job.observation_session_id().map(str::to_owned))
            .or_else(|| request.registered_session_id.clone());

        let (persisted_cleanup_instance, persisted_cleanup_session_id, notice_state) =
            if cleanup_required {
                (
                    cleanup_instance.as_deref(),
                    cleanup_session_id.as_deref(),
                    ReceiverDeliveryState::CleanupGated,
                )
            } else {
                (None, None, ReceiverDeliveryState::Ready)
            };

        let notice_rendered = match response_intent::insert_with_state(
            &transaction,
            job.id(),
            job.token(),
            job.inbound(),
            ReceiverResponseKind::UnavailableNotice,
            CANCELED_NOTICE_BODY,
            notice_state,
            now,
        ) {
            Ok(_) => true,
            Err(error) if error.is::<ReceiverDeliveryRenderError>() => false,
            Err(error) => return Err(error),
        };

        let terminal_state = if notice_rendered && !cleanup_required {
            "answer-ready"
        } else {
            "failed"
        };
        let last_error = if notice_rendered {
            ReceiverReconciliationReason::RecoveryShutdown.as_str()
        } else {
            "notice-no-authorized-destination"
        };

        // Suppress obsolete unsent SMS progress receipt for this exact job/token.
        transaction.execute(
            "DELETE FROM meta WHERE key = ?1 AND value = ?2",
            rusqlite::params![
                format!("receiver-start:{}", job.id()),
                job.token().to_string(),
            ],
        )?;

        let updated = transaction.execute(
            &format!(
                "UPDATE receiver_jobs
                 SET state = ?1,
                     claim_owner = NULL,
                     claim_expires_at_unix_ms = NULL,
                     retry_at_unix_ms = NULL,
                     retry_from_state = NULL,
                     observation_instance = NULL,
                     observation_session_id = NULL,
                     observation_revision = 0,
                     attempt_accepted_at_unix_ms = NULL,
                     attempt_progressing_at_unix_ms = NULL,
                     latest_progress_at_unix_ms = NULL,
                     launch_expires_at_unix_ms = NULL,
                     acceptance_expires_at_unix_ms = NULL,
                     progress_expires_at_unix_ms = NULL,
                     last_error = ?2,
                     recovery_cleanup_instance = ?3,
                     recovery_cleanup_session_id = ?4,
                     updated_at_unix_ms = ?5
                 WHERE workspace_id = ?6 AND job_id = ?7
                   AND {EXACT_SNAPSHOT_SQL} = ?8"
            ),
            rusqlite::params![
                terminal_state,
                last_error,
                persisted_cleanup_instance,
                persisted_cleanup_session_id,
                now,
                &self.workspace_id,
                job.id().to_string(),
                &candidate.exact_snapshot,
            ],
        )?;
        if updated != 1 {
            return Ok(CancelOutcome::Stale);
        }

        if !cleanup_required && request.instance.is_some() {
            release_registration(
                &transaction,
                &self.workspace_id,
                job.conversation_id(),
                request.instance.as_deref(),
                now,
            )?;
        }

        transaction.commit()?;

        let cleanup = cleanup_required.then(|| {
            ReceiverReconciliationEffect::new(
                ReceiverReconciliationAction::TerminalFailure,
                ReceiverReconciliationReason::RecoveryShutdown,
                job.id(),
                job.token(),
                cleanup_instance,
                cleanup_session_id,
            )
        });
        Ok(CancelOutcome::Canceled { cleanup })
    }

    /// Atomically release the exact session registration (when provided) and
    /// terminalize an uncertain ordinary launch once local shutdown and
    /// artifact removal are confirmed, inserting at most one
    /// `unavailable-notice` and preventing pre-spawn retry of uncertain work.
    pub fn terminalize_uncertain_receiver_launch(
        &self,
        job_id: crate::state::ReceiverJobId,
        token: crate::state::ReceiverJobToken,
        owner: &str,
        attribution: Option<&crate::state::ReceiverSessionAttribution>,
        now_unix_ms: u64,
    ) -> Result<bool> {
        let owner = validated_owner(owner)?;
        let now = to_i64(now_unix_ms, "uncertain launch terminalization time")?;
        let transaction = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let Some(candidate) = candidate_for_job(&transaction, &self.workspace_id, job_id)? else {
            return Ok(false);
        };
        let Some(job) = load_receiver_job(&transaction, &self.workspace_id, job_id)? else {
            return Ok(false);
        };
        if job.token() != token
            || job.attempt_kind() != crate::state::ReceiverAttemptKind::Ordinary
            || candidate.owner.as_deref() != Some(owner)
            || !matches!(
                job.state(),
                ReceiverJobState::Claimed
                    | ReceiverJobState::Launching
                    | ReceiverJobState::Launched
            )
        {
            return Ok(false);
        }
        if let Some(attribution) = attribution {
            super::support::release_registration(
                &transaction,
                &self.workspace_id,
                attribution.conversation_id(),
                Some(attribution.instance()),
                now,
            )?;
        }
        let effect = super::terminal::terminalize_without_observed_cleanup(
            transaction,
            &self.workspace_id,
            &candidate,
            &job,
            ReceiverReconciliationReason::PreAcceptanceExhausted,
            now,
            false,
        )?;
        Ok(effect.is_some())
    }

    /// Durably fence an uncertain ordinary launch in SQLite (`state = 'failed'`,
    /// `claim_owner = NULL`, `recovery_cleanup_instance`/`session_id`, and a
    /// `CleanupGated` unavailable-notice) so neither 120s `launch_expires_at`
    /// nor crash/restart can ever trigger `RequeuePreAcceptance` duplicate work.
    pub fn fence_uncertain_ordinary_launch(
        &self,
        job_id: crate::state::ReceiverJobId,
        token: crate::state::ReceiverJobToken,
        owner: &str,
        registration: &crate::state::ReceiverSessionAttribution,
        now_unix_ms: u64,
    ) -> Result<Option<String>> {
        let owner = validated_owner(owner)?;
        anyhow::ensure!(
            registration.scope().workspace_id().to_string() == self.workspace_id,
            "uncertain ordinary launch fence belongs to another workspace"
        );
        let now = to_i64(now_unix_ms, "uncertain launch fence time")?;
        let transaction = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let Some(candidate) = candidate_for_job(&transaction, &self.workspace_id, job_id)? else {
            return Ok(None);
        };
        let Some(job) = load_receiver_job(&transaction, &self.workspace_id, job_id)? else {
            return Ok(None);
        };
        if job.token() != token
            || job.attempt_kind() != crate::state::ReceiverAttemptKind::Ordinary
            || job.conversation_id() != registration.conversation_id()
            || registration.instance() != owner
        {
            return Ok(None);
        }
        if candidate.state == ReceiverJobState::Failed
            && candidate.owner.is_none()
            && job.recovery_cleanup_instance() == Some(registration.instance())
            && let Some(fenced_id) = job.recovery_cleanup_session_id()
        {
            return Ok(Some(fenced_id.to_owned()));
        }
        if candidate.owner.as_deref() != Some(owner)
            || !matches!(
                candidate.state,
                ReceiverJobState::Claimed
                    | ReceiverJobState::Launching
                    | ReceiverJobState::Launched
            )
        {
            return Ok(None);
        }
        if matches!(
            inspect_terminal_intents(&transaction, job.id(), job.token())?,
            ExistingTerminalIntent::FinalAnswer
        ) {
            return Ok(None);
        }
        let locked_session_id: String = transaction
            .query_row(
                "SELECT agent_session_id FROM brain_sessions
                 WHERE workspace_id = ?1 AND agent_kind = ?2 AND actor_id = ?3
                   AND channel = ?4 AND brain_instance_id = ?5 AND locked_pid IS NOT NULL
                   AND COALESCE(source, '') != 'fork'
                 ORDER BY last_active_at DESC LIMIT 1",
                rusqlite::params![
                    self.workspace_id,
                    registration.scope().agent_kind().as_str(),
                    registration.scope().actor().user_id().as_str(),
                    registration.scope().actor().channel().as_str(),
                    registration.instance(),
                ],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_else(|| registration.registered_session().as_str().to_owned());
        let notice_inserted = super::terminal::insert_unavailable_notice(
            &transaction,
            &job,
            ReceiverDeliveryState::CleanupGated,
            now,
        )?;
        let last_error = if notice_inserted {
            ReceiverReconciliationReason::PreAcceptanceExhausted.as_str()
        } else {
            ReceiverReconciliationReason::NoticeNoAuthorizedDestination.as_str()
        };
        let sql = format!(
            "UPDATE receiver_jobs
             SET state = 'failed', claim_owner = NULL, claim_expires_at_unix_ms = NULL,
                 retry_at_unix_ms = NULL, retry_from_state = NULL, last_error = ?5,
                 observation_instance = NULL, observation_session_id = NULL,
                 observation_revision = 0, attempt_accepted_at_unix_ms = NULL,
                 attempt_progressing_at_unix_ms = NULL, latest_progress_at_unix_ms = NULL,
                 launch_expires_at_unix_ms = NULL, acceptance_expires_at_unix_ms = NULL,
                 progress_expires_at_unix_ms = NULL,
                 recovery_cleanup_instance = ?6, recovery_cleanup_session_id = ?7,
                 updated_at_unix_ms = ?8
             WHERE workspace_id = ?1 AND job_id = ?2 AND job_token = ?3
               AND state = ?4 AND attempt_kind = 'ordinary' AND claim_owner = ?6
               AND {EXACT_SNAPSHOT_SQL} = ?9"
        );
        let updated = transaction.execute(
            &sql,
            rusqlite::params![
                self.workspace_id,
                job_id.to_string(),
                token.to_string(),
                candidate.state.as_str(),
                last_error,
                registration.instance(),
                locked_session_id,
                now,
                candidate.exact_snapshot,
            ],
        )?;
        if updated != 1 {
            return Ok(None);
        }
        transaction.commit()?;
        Ok(Some(locked_session_id))
    }
}
