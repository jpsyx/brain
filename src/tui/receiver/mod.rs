//! Durable receiver-run scheduling and session ownership.

pub(crate) mod attachments;
mod failure;
pub(crate) mod planning;
mod run;
mod runtime;
mod session;

#[cfg(test)]
mod failure_tests;
#[cfg(test)]
mod planning_tests;
#[cfg(test)]
mod runtime_tests;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod test_support;

pub(crate) use failure::cleanup_receiver_launch;
#[cfg(test)]
pub(crate) use failure::rollback_receiver_launch;
pub(crate) use run::{
    ActiveReceiverRun, ClaimedReceiverRun, CleanupPendingReceiverRun, DurableReceiverRun,
    IssuedReceiverRun, IssuedRecoveryRun, LaunchCleanupPendingReceiverRun, PreSpawnRecoveryCleanup,
    PreSpawnRecoveryOutcome, PreparedReceiverController, PreparingReceiverRun,
    PreparingRecoveryRun, ProbedReceiverController, ProbingReceiverRun, ProbingRecoveryRun,
    ReceiverAnswerControllerCleanup, ReceiverCleanupAuthority, ReceiverEffectOutcome,
    SpawnedRecoveryRun, SpawnedRecoveryStage,
};
pub(crate) use runtime::{
    EngineFreshness, EngineFreshnessRequest, LaunchHold, ReceiverRuntime, SyncGateObservation,
    SyncGatePoll, engine_freshness,
};
#[cfg(test)]
pub(crate) use runtime::{
    ReceiverAnswerCleanupEvent, ReceiverCleanupBoundary, ReceiverLaunchBoundary,
};
pub(crate) use session::{ReceiverRunIdentity, ReceiverSessionRegistration, ReceiverSessionStore};
