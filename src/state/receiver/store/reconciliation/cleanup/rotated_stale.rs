use anyhow::Result;

use crate::state::{ReceiverJobId, ReceiverJobToken};

/// Inspect all non-NULL `locked_pid` values for the exact
/// `(workspace_id, brain_instance_id, agent_kind, actor_id, channel)` tuple
/// when an ordinary failed job's fenced placeholder row `P` has
/// `locked_pid IS NULL` due to a post-fence / pre-`revoke_grant` rotation to
/// a non-fork session row `N`. Excludes `fresh_conflict`
/// (`recovery-native-session-unavailable`) and `'fork'` rows.
pub(super) fn locked_pids(
    connection: &rusqlite::Connection,
    workspace_id: &str,
    job_id: ReceiverJobId,
    token: ReceiverJobToken,
    instance: &str,
    fenced_session_id: &str,
) -> Result<Vec<i64>> {
    let mut statement = connection.prepare(
        "SELECT rotated.locked_pid
         FROM receiver_jobs AS job
         JOIN receiver_conversations AS conversation
           ON conversation.workspace_id = job.workspace_id
          AND conversation.conversation_id = job.conversation_id
          AND conversation.channel = job.channel
         JOIN receiver_session_registrations AS registration
           ON registration.workspace_id = conversation.workspace_id
          AND registration.conversation_id = conversation.conversation_id
          AND registration.actor_id = conversation.user_id
          AND registration.channel = conversation.channel
         JOIN brain_sessions AS fenced
           ON fenced.workspace_id = registration.workspace_id
          AND fenced.brain_instance_id = registration.brain_instance_id
          AND fenced.agent_kind = registration.agent_kind
          AND fenced.actor_id = registration.actor_id
          AND fenced.channel = registration.channel
          AND fenced.agent_session_id = ?5
          AND fenced.locked_pid IS NULL
          AND COALESCE(fenced.source, '') != 'fork'
         JOIN brain_sessions AS rotated
           ON rotated.workspace_id = registration.workspace_id
          AND rotated.brain_instance_id = registration.brain_instance_id
          AND rotated.agent_kind = registration.agent_kind
          AND rotated.actor_id = registration.actor_id
          AND rotated.channel = registration.channel
          AND rotated.locked_pid IS NOT NULL
          AND COALESCE(rotated.source, '') != 'fork'
         WHERE job.workspace_id = ?1 AND job.job_id = ?2
           AND job.job_token = ?3
           AND job.state = 'failed' AND job.attempt_kind = 'ordinary'
           AND job.claim_owner IS NULL
           AND job.claim_expires_at_unix_ms IS NULL
           AND COALESCE(job.last_error, '') != 'recovery-native-session-unavailable'
           AND job.recovery_cleanup_instance = ?4
           AND job.recovery_cleanup_session_id = ?5
           AND registration.brain_instance_id = ?4
           AND registration.actual_session_id IS NULL",
    )?;
    let rows = statement.query_map(
        rusqlite::params![
            workspace_id,
            job_id.to_string(),
            token.to_string(),
            instance,
            fenced_session_id,
        ],
        |row| row.get::<_, i64>(0),
    )?;
    let mut pids = Vec::new();
    for pid in rows {
        pids.push(pid?);
    }
    Ok(pids)
}
