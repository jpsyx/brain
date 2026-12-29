//! Persistent state shared across `brain` shells and the Claude
//! SessionStart hook.
//!
//! Backed by SQLite (WAL mode) so multiple `brain` shells and the hook
//! script (a separate process) can read/write the same DB without
//! clobbering or busy-waiting. Mirrors the `tasks` sibling project's state
//! layer, scoped to what brain needs.
//!
//! Eight tables, plus `retired_frontend_rows` once a frontend Brain no longer runs
//! leaves rows behind for a downgrade to restore:
//! - `brain_sessions` stores frontend sessions with immutable workspace,
//!   actor, and channel attribution. `locked_pid` is the PID of the live brain shell currently
//!   driving that session (NULL when free). Manual sessions resume their exact
//!   saved native mapping; only unmapped Main adopts the most-recent eligible
//!   free session. Exit releases each manual identity's exact lock, and stale
//!   locks (dead PIDs) are reaped on startup. Scoped locks keep two terminals
//!   off the same conversation thread.
//! - `manual_sessions` gives user-managed brain-panel sessions stable Brain
//!   identities, unique titles, and ordered Main/additional roles while
//!   linking each one to its current `brain_sessions` row.
//! - `meta` is a small key/value store; today just the `panel_side` layout
//!   preference (which side the brain panel sits on).
//! - `receiver_conversations` stores one logical workspace/user/channel
//!   lineage with its portable transcript and current native session binding.
//! - `receiver_jobs` stores immutable accepted inputs, explicit lifecycle and
//!   retry state, plus expiring non-destructive claim ownership.
//! - `receiver_session_registrations` stores exact frontend session ownership
//!   for isolated receiver runs.
//! - `receiver_deliveries` stores one frozen response envelope and its
//!   provider-attempt state per job and semantic response kind.
//! - `receiver_answer_cleanups` stores content-free, exact cleanup authority
//!   after an answer releases agent ownership.
//!
//! The SessionStart hook requires the selected workspace/actor variables
//! plus `BRAIN_INSTANCE_ID` and the selected UUID-scoped `BRAIN_STATE_DB`.
//! `BRAIN_PID` supplies optional lock ownership. Incomplete attribution means
//! ambient Claude usage, so the hook no-ops.

use std::path::Path;

use crate::agent::CompletionStatus;
pub use crate::agent::SessionScope;
use anyhow::{Context, Result};
use rusqlite::Connection;

#[allow(unused_imports)]
pub(crate) use manual_session::store::{
    MainReservation, ManualSessionStoreError, ManualUndoReceipt,
};

/// Wall-clock provider (unix seconds). Production uses [`system_clock`];
/// tests inject a deterministic value.
pub type Clock = fn() -> i64;

/// Process-liveness probe. Production uses [`system_pid_alive`]; tests
/// inject a deterministic predicate.
pub type PidAlive = fn(i32) -> bool;

#[must_use]
pub fn system_clock() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// True if a process with `pid` currently exists. Implemented via `kill -0`,
/// which sends no signal — it only checks existence — so it stays
/// dependency-free and `unsafe`-free.
#[must_use]
pub fn system_pid_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    std::process::Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Which side of the screen the brain (Claude) panel sits on. The fuzzy
/// search panel takes the other side. Persisted in `meta('panel_side')`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelSide {
    Left,
    Right,
}

impl PanelSide {
    /// Default: brain panel on the right, search on the left.
    pub const DEFAULT: Self = Self::Right;

    #[must_use]
    pub const fn flipped(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }

    #[must_use]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    #[must_use]
    fn parse(s: &str) -> Self {
        match s {
            "left" => Self::Left,
            _ => Self::Right,
        }
    }
}

pub struct Db {
    ownership: Option<crate::ownership::handle::Ownership>,
    conn: Connection,
    workspace_id: String,
    clock: Clock,
    pid_alive: PidAlive,
}

mod database;
mod frontend_contract;
mod manual_session;
mod receiver;
mod retired_frontend;
mod session_store;
mod skills;
pub(crate) use frontend_contract::down_path as frontend_contract_down;
#[cfg(test)]
pub(crate) use manual_session::schema::VERSION as CURRENT_SCHEMA_VERSION;
pub(crate) use manual_session::schema::down_path as manual_session_schema_down;
pub(crate) use receiver::schema::down_cleanup_fence_path as receiver_recovery_cleanup_schema_down;
pub(crate) use receiver::schema::down_cutover_path as receiver_notice_cutover_schema_down;
pub(crate) use receiver::schema::down_delivery_path as receiver_delivery_schema_down;
pub(crate) use receiver::schema::down_observation_to_registration_path as receiver_observation_schema_down;
pub(crate) use receiver::schema::down_path as receiver_schema_down;
pub(crate) use receiver::schema::down_recovery_to_observation_path as receiver_recovery_schema_down;
pub(crate) use receiver::schema::down_registration_to_launch_path as receiver_registration_schema_down;
pub(crate) use receiver::schema::down_to_previous_path as receiver_launch_schema_down;
pub(crate) use receiver::schema::down_unavailable_notice_path as receiver_unavailable_notice_schema_down;
pub(crate) use retired_frontend::{
    needs_retiring as holds_retired_frontend, restore_path as restore_retired_frontend,
};
pub use receiver::{
    CANCELED_NOTICE_BODY, CancelOutcome, CancelRequest, EmailLineage, EmailLineageError,
    MAX_RECEIVER_ANSWER_BYTES, MAX_RECEIVER_LAUNCH_ATTEMPTS,
    MAX_RECEIVER_RECOVERY_ATTEMPTS, ReceiverAcceptance, ReceiverAnswerCleanup, ReceiverAttemptKind,
    ReceiverClaim, ReceiverCompletionOutcome, ReceiverCompletionRequest, ReceiverConversation,
    ReceiverConversationId, ReceiverConversationIdentity, ReceiverDeliveryAmbiguity,
    ReceiverDeliveryApplyOutcome, ReceiverDeliveryAttemptId, ReceiverDeliveryClaim,
    ReceiverDeliveryCounts, ReceiverDeliveryDecision, ReceiverDeliveryEnvelope,
    ReceiverDeliveryErrorCategory, ReceiverDeliveryId, ReceiverDeliveryPolicySnapshot,
    ReceiverDeliveryRenderError, ReceiverDeliveryRetryMetadata, ReceiverDeliveryState,
    ReceiverDeliveryStatus, ReceiverEmailEnvelope, ReceiverFallbackDestination,
    ReceiverFallbackPlan, ReceiverJob, ReceiverJobId, ReceiverJobState, ReceiverJobToken,
    ReceiverLaunchFailure, ReceiverLaunchObservation, ReceiverLaunchRetryOutcome,
    ReceiverLifecycleDeadlines, ReceiverNonterminalObservationPhase, ReceiverObservation,
    ReceiverObservationSet, ReceiverProviderCapability, ReceiverProviderReference,
    ReceiverProviderResultClass, ReceiverReconciliationAction, ReceiverReconciliationEffect,
    ReceiverReconciliationReason, ReceiverRecoveryCleanupOutcome, ReceiverRecoveryDecision,
    ReceiverRecoveryFailure, ReceiverRecoverySnapshot, ReceiverResponseKind, ReceiverRunClaim,
    ReceiverSessionAttribution, ReceiverSessionBinding, ReceiverSessionBindingError,
    ReceiverSessionPlan, ReceiverSmsEnvelope, ReceiverWorkPhase, ReceiverWorkSummary,
    decide_receiver_delivery, decide_receiver_recovery, plan_receiver_fallback,
    receiver_acceptance_expires_at, receiver_delivery_replay_window_is_expired,
    receiver_delivery_retry_is_due, receiver_launch_expires_at, receiver_recovery_expires_at,
    receiver_transcript_has_exact_turn, render_receiver_delivery, render_receiver_transcript,
};
#[cfg(test)]
mod tests;

mod protection;
