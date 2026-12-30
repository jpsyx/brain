//! A claim that is kept or given back while its TUI may not start the agent.

use anyhow::Result;

use super::super::{diag, to_i64, validated_owner};
use crate::state::{Db, ReceiverJobId, receiver_launch_expires_at};

impl Db {
    /// Keep one exact live claim whose agent has not started, with a fresh
    /// launch deadline. To wait is not to fail a launch.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid owner or claim interval, an unrepresentable
    /// timestamp, or a database failure.
    pub fn hold_receiver_launch(
        &self,
        job_id: ReceiverJobId,
        owner: &str,
        now_unix_ms: u64,
        expires_at_unix_ms: u64,
    ) -> Result<bool> {
        let owner = validated_owner(owner)?;
        anyhow::ensure!(
            expires_at_unix_ms > now_unix_ms,
            "receiver claim expiry must follow renewal time"
        );
        let held = self.conn.execute(
            "UPDATE receiver_jobs
             SET claim_expires_at_unix_ms = ?5, launch_expires_at_unix_ms = ?6,
                 updated_at_unix_ms = ?4
             WHERE workspace_id = ?1 AND job_id = ?2 AND claim_owner = ?3
               AND claim_expires_at_unix_ms > ?4
               AND launch_expires_at_unix_ms > ?4
               AND (
                 state IN ('claimed', 'launching')
                 OR (state = 'retrying' AND retry_from_state IN ('claimed', 'launching'))
               )",
            rusqlite::params![
                self.workspace_id,
                job_id.to_string(),
                owner,
                to_i64(now_unix_ms, "receiver hold time")?,
                to_i64(expires_at_unix_ms, "receiver hold expiry")?,
                to_i64(
                    receiver_launch_expires_at(now_unix_ms),
                    "receiver launch expiry"
                )?,
            ],
        )? == 1;
        if !held {
            diag::log_rejected("hold-launch", "cas-miss");
        }
        Ok(held)
    }

    /// Give one exact claim whose agent has not started back to the queue. The
    /// job is due at once, and the attempt is not counted.
    ///
    /// After the launch deadline nothing changes: then the recovery policy
    /// decides what the attempt costs. The caller must know that no agent runs,
    /// because the state `launching` alone does not say so.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid owner, an unrepresentable timestamp, or a
    /// database failure.
    pub fn release_receiver_launch(
        &self,
        job_id: ReceiverJobId,
        owner: &str,
        now_unix_ms: u64,
    ) -> Result<bool> {
        let owner = validated_owner(owner)?;
        let released = self.conn.execute(
            // A recovery continues work that an agent had accepted. It must not
            // look like a message that never started, which `/restart` drops.
            "UPDATE receiver_jobs
             SET retry_from_state = CASE
                   WHEN attempt_kind = 'recovery' THEN 'accepted'
                   WHEN state = 'retrying' THEN retry_from_state
                   ELSE state END,
                 state = 'retrying', retry_at_unix_ms = ?4,
                 claim_owner = NULL, claim_expires_at_unix_ms = NULL,
                 launch_expires_at_unix_ms = NULL,
                 observation_instance = NULL, observation_session_id = NULL,
                 observation_revision = 0, updated_at_unix_ms = ?4
             WHERE workspace_id = ?1 AND job_id = ?2 AND claim_owner = ?3
               AND launch_expires_at_unix_ms > ?4
               AND (
                 state IN ('claimed', 'launching')
                 OR (state = 'retrying' AND retry_from_state IN ('claimed', 'launching'))
               )",
            rusqlite::params![
                self.workspace_id,
                job_id.to_string(),
                owner,
                to_i64(now_unix_ms, "receiver release time")?,
            ],
        )? == 1;
        if !released {
            diag::log_rejected("release-launch", "cas-miss");
        }
        Ok(released)
    }
}
