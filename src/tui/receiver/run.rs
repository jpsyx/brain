//! Transient local effects for the durably authorized receiver run between ticks.

use crate::agent::{AgentController, PendingLaunch, PreparedLaunch};
use crate::state::{ReceiverReconciliationEffect, ReceiverRunClaim, ReceiverSessionAttribution};
use crate::tui::app_brain::receiver::preparation::PreparationAuthority;
use crate::tui::model::{SessionHandle, SessionTabId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReceiverEffectOutcome {
    Completed,
    FreshnessPending,
}

pub(crate) enum DurableReceiverRun {
    Idle,
    Claimed(ClaimedReceiverRun),
    Probing(ProbingReceiverRun),
    Preparing(PreparingReceiverRun),
    Issued(IssuedReceiverRun),
    RecoveryClaimed(ClaimedReceiverRun),
    RecoveryProbing(ProbingRecoveryRun),
    RecoveryPreparing(PreparingRecoveryRun),
    RecoveryIssued(IssuedRecoveryRun),
    RecoveryPreSpawnCleanup(PreSpawnRecoveryCleanup),
    RecoverySpawned(SpawnedRecoveryRun),
    Active(ActiveReceiverRun),
    Exited(ActiveReceiverRun),
    AnswerCleanupPending(ActiveReceiverRun),
    CleanupPending(CleanupPendingReceiverRun),
    LaunchCleanupPending(LaunchCleanupPendingReceiverRun),
}

pub(crate) struct ProbedReceiverController {
    pub(crate) controller: AgentController,
    pub(crate) availability: Result<(), crate::agent::AgentError>,
    pub(crate) resume_exists: Option<Result<bool, crate::agent::AgentError>>,
}

pub(crate) struct ProbingReceiverRun {
    pub(crate) handle: SessionHandle,
    pub(crate) claimed: ClaimedReceiverRun,
    pub(crate) staged_attachments: super::attachments::PreparedReceiverAttachments,
    pub(crate) capability_plan: Option<crate::access::CapabilityPlan>,
    pub(crate) authority: PreparationAuthority,
    pub(crate) budget: crate::agent::Budget,
    pub(crate) cancel: crate::agent::CancelToken,
    pub(crate) pending: PendingLaunch<ProbedReceiverController>,
}

pub(crate) struct ProbingRecoveryRun {
    pub(crate) handle: SessionHandle,
    pub(crate) claimed: ClaimedReceiverRun,
    pub(crate) kind: crate::agent::AgentKind,
    pub(crate) capability_plan: Option<crate::access::CapabilityPlan>,
    pub(crate) authority: PreparationAuthority,
    pub(crate) budget: crate::agent::Budget,
    pub(crate) cancel: crate::agent::CancelToken,
    pub(crate) pending: PendingLaunch<ProbedReceiverController>,
}

pub(crate) struct PreparedReceiverController {
    pub(crate) controller: AgentController,
    pub(crate) prepared: PreparedLaunch,
}

pub(crate) struct PreparingReceiverRun {
    pub(crate) handle: SessionHandle,
    pub(crate) claimed: ClaimedReceiverRun,
    pub(crate) staged_attachments: super::attachments::PreparedReceiverAttachments,
    pub(crate) attribution: ReceiverSessionAttribution,
    pub(crate) authority: PreparationAuthority,
    pub(crate) pending: PendingLaunch<PreparedReceiverController>,
}

/// Unlike preparation, the transport may have started. Keep the exact
/// registration and staged files until adoption or checked shutdown.
pub(crate) struct IssuedReceiverRun {
    pub(crate) handle: SessionHandle,
    pub(crate) claimed: ClaimedReceiverRun,
    pub(crate) staged_attachments: super::attachments::PreparedReceiverAttachments,
    pub(crate) attribution: ReceiverSessionAttribution,
    pub(crate) authority: PreparationAuthority,
    pub(crate) spawn: crate::agent::IssuedSpawn,
    pub(crate) canceled: bool,
}

impl IssuedReceiverRun {
    pub(crate) fn cancel(&mut self) {
        self.canceled = true;
        self.spawn.cancel();
    }
}

pub(crate) struct PreparingRecoveryRun {
    pub(crate) handle: SessionHandle,
    pub(crate) claimed: ClaimedReceiverRun,
    pub(crate) attribution: ReceiverSessionAttribution,
    pub(crate) pid: i32,
    pub(crate) authority: PreparationAuthority,
    pub(crate) pending: PendingLaunch<PreparedReceiverController>,
}

/// The worker may already have entered the transport. Keep its exact recovery
/// registration until activation or checked shutdown.
pub(crate) struct IssuedRecoveryRun {
    pub(crate) handle: SessionHandle,
    pub(crate) claimed: ClaimedReceiverRun,
    pub(crate) attribution: ReceiverSessionAttribution,
    pub(crate) pid: i32,
    pub(crate) authority: PreparationAuthority,
    pub(crate) spawn: crate::agent::IssuedSpawn,
    pub(crate) canceled: bool,
    pub(crate) cleanup_authority: ReceiverCleanupAuthority,
    pub(crate) answer_won: bool,
}

impl IssuedRecoveryRun {
    pub(crate) fn cancel(&mut self) {
        self.canceled = true;
        self.spawn.cancel();
    }
}

pub(crate) struct ClaimedReceiverRun {
    pub(crate) claim: ReceiverRunClaim,
    pub(crate) identity: super::ReceiverRunIdentity,
    pub(crate) freshness_ready: bool,
}

pub(crate) struct ActiveReceiverRun {
    pub(crate) claim: ReceiverRunClaim,
    pub(crate) attribution: ReceiverSessionAttribution,
    pub(crate) tab_id: SessionTabId,
    /// A revoked launch cannot resume observation if its cursor recovers.
    pub(crate) local_stop_pending: bool,
    pub(crate) _attachments: super::attachments::PreparedReceiverAttachments,
}

pub(crate) struct ReceiverAnswerControllerCleanup {
    pub(crate) active: ActiveReceiverRun,
    pub(crate) controller: AgentController,
    pub(crate) shutdown_confirmed: bool,
}

pub(crate) enum PreSpawnRecoveryOutcome {
    RestoreClaim,
    Lost,
    Failure(crate::state::ReceiverRecoveryFailure),
    ResumeUnavailable,
}

pub(crate) struct PreSpawnRecoveryCleanup {
    pub(crate) claimed: ClaimedReceiverRun,
    pub(crate) controller: AgentController,
    pub(crate) attribution: Option<ReceiverSessionAttribution>,
    pub(crate) outcome: PreSpawnRecoveryOutcome,
    pub(crate) cleanup_authority: ReceiverCleanupAuthority,
    pub(crate) shutdown_complete: bool,
    pub(crate) defer_once: bool,
}

pub(crate) enum ReceiverCleanupAuthority {
    Unresolved,
    Exact(ReceiverReconciliationEffect),
}

pub(crate) enum SpawnedRecoveryStage {
    PostSpawnOwner(AgentController),
    PostAllocationOwner(SessionTabId),
    CleanupDetached(AgentController),
    CleanupTabbed(SessionTabId),
    /// The tab was removed after its shutdown was confirmed. Keeping
    /// `PostAllocationOwner` here would re-run the owner check for a tab that
    /// no longer exists.
    CleanupTabRemoved,
}

pub(crate) struct SpawnedRecoveryRun {
    pub(crate) handle: SessionHandle,
    pub(crate) authority: PreparationAuthority,
    pub(crate) answer_won: bool,
    pub(crate) claimed: ClaimedReceiverRun,
    pub(crate) attribution: ReceiverSessionAttribution,
    pub(crate) pid: i32,
    pub(crate) stage: SpawnedRecoveryStage,
    pub(crate) durable_launch_committed: bool,
    pub(crate) cleanup_authority: ReceiverCleanupAuthority,
    pub(crate) shutdown_complete: bool,
    pub(crate) artifacts_removed: bool,
    pub(crate) defer_once: bool,
}

impl SpawnedRecoveryRun {
    /// Once revoked, an interrupted authorization cannot be resumed.
    pub(crate) fn cancel(&mut self) {
        use SpawnedRecoveryStage as Stage;
        self.stage = match std::mem::replace(&mut self.stage, Stage::CleanupTabRemoved) {
            Stage::PostSpawnOwner(controller) => Stage::CleanupDetached(controller),
            Stage::PostAllocationOwner(tab_id) => Stage::CleanupTabbed(tab_id),
            cleanup => cleanup,
        };
    }
}

pub(crate) struct CleanupPendingReceiverRun {
    pub(crate) active: ActiveReceiverRun,
    pub(crate) effect: ReceiverReconciliationEffect,
    pub(crate) shutdown_complete: bool,
    pub(crate) artifacts_removed: bool,
    pub(crate) defer_once: bool,
}

pub(crate) struct LaunchCleanupPendingReceiverRun {
    pub(crate) claimed: ClaimedReceiverRun,
    pub(crate) attribution: ReceiverSessionAttribution,
    pub(crate) controller: AgentController,
    pub(crate) attachments: super::attachments::PreparedReceiverAttachments,
    pub(crate) fenced_session_id: Option<String>,
    pub(crate) shutdown_complete: bool,
    pub(crate) artifacts_removed: bool,
    pub(crate) defer_once: bool,
}
