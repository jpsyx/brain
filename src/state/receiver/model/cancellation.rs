//! Typed request and atomic outcome for explicit receiver job cancellation.

use std::fmt;

use crate::actor::ActorContext;
use crate::agent::AgentKind;
use crate::server::receiver::Channel;
use crate::state::{
    ReceiverAttemptKind, ReceiverConversationId, ReceiverJobId, ReceiverJobToken,
    ReceiverReconciliationEffect,
};
use crate::workspace::WorkspaceId;

/// Exact user-facing notice body when an unanswered receiver job is canceled
/// explicitly in Brain.
pub const CANCELED_NOTICE_BODY: &str =
    "This request was canceled in Brain. Please send it again if you still need help.";

/// Scoped snapshot identifying the exact in-flight receiver attempt to cancel.
/// Raw tokens are redacted from `Debug` output.
#[derive(Clone, PartialEq, Eq)]
pub struct CancelRequest {
    pub workspace_id: WorkspaceId,
    pub job_id: ReceiverJobId,
    pub token: ReceiverJobToken,
    pub conversation_id: ReceiverConversationId,
    pub actor: ActorContext,
    pub channel: Channel,
    pub agent_kind: AgentKind,
    pub attempt_kind: ReceiverAttemptKind,
    pub claim_owner: String,
    pub instance: Option<String>,
    pub pid: i32,
    pub handle_generation: u64,
    pub registered_session_id: Option<String>,
    pub actual_session_id: Option<String>,
    pub observation_revision: Option<u64>,
    pub spawned_locally: bool,
    pub now_unix_ms: u64,
}

impl fmt::Debug for CancelRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancelRequest")
            .field("workspace_id", &self.workspace_id)
            .field("job_id", &self.job_id)
            .field("token", &"<redacted>")
            .field("conversation_id", &self.conversation_id)
            .field("channel", &self.channel)
            .field("agent_kind", &self.agent_kind)
            .field("attempt_kind", &self.attempt_kind)
            .field("claim_owner", &self.claim_owner)
            .field("instance", &self.instance)
            .field("pid", &self.pid)
            .field("handle_generation", &self.handle_generation)
            .field("spawned_locally", &self.spawned_locally)
            .field("now_unix_ms", &self.now_unix_ms)
            .finish_non_exhaustive()
    }
}

/// Atomic SQLite decision for an explicit receiver cancellation attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CancelOutcome {
    /// Cancellation won the transaction; optional cleanup effect gates notice
    /// delivery until spawned child shutdown and artifact removal complete.
    Canceled {
        cleanup: Option<ReceiverReconciliationEffect>,
    },
    /// A final answer already won and was committed for this job.
    AnswerWon,
    /// The job is already in a terminal non-answer state (e.g., duplicate cancel).
    AlreadyTerminal,
    /// Claim ownership, attempt kind, deadline, or snapshot no longer matches.
    Stale,
    /// Observation revision advanced on this same attempt; re-read before deciding.
    Reobserve,
}
