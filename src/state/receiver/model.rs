//! Durable receiver data types grouped by lifecycle responsibility.

mod answer_cleanup;
mod cancellation;
mod claim;
mod conversation;
mod delivery;
mod effect;
mod identity;
mod job;
mod observation;
mod work_summary;

pub use answer_cleanup::ReceiverAnswerCleanup;
pub use cancellation::{CANCELED_NOTICE_BODY, CancelOutcome, CancelRequest};
pub use claim::{ReceiverAcceptance, ReceiverClaim, ReceiverRunClaim};
pub use conversation::{
    ReceiverConversation, ReceiverSessionBinding, ReceiverSessionBindingError, ReceiverSessionPlan,
};
pub use delivery::{
    ReceiverDeliveryAmbiguity, ReceiverDeliveryApplyOutcome, ReceiverDeliveryAttemptId,
    ReceiverDeliveryClaim, ReceiverDeliveryCounts, ReceiverDeliveryEnvelope,
    ReceiverDeliveryErrorCategory, ReceiverDeliveryId, ReceiverDeliveryRenderError,
    ReceiverDeliveryRetryMetadata, ReceiverDeliveryState, ReceiverDeliveryStatus,
    ReceiverEmailEnvelope, ReceiverProviderReference, ReceiverResponseKind, ReceiverSmsEnvelope,
    render_receiver_delivery,
};
pub use effect::{
    MAX_RECEIVER_LAUNCH_ATTEMPTS, ReceiverLaunchFailure, ReceiverLaunchRetryOutcome,
    ReceiverReconciliationAction, ReceiverReconciliationEffect, ReceiverReconciliationReason,
    ReceiverRecoveryCleanupOutcome, ReceiverRecoveryFailure,
};
pub use identity::{
    ReceiverConversationId, ReceiverJobId, ReceiverJobToken, ReceiverSessionAttribution,
};
pub use job::ReceiverJob;
pub(super) use job::{
    ReceiverObservationMetadata, ReceiverRecoveryMetadata, ReceiverRetryMetadata,
    ReceiverStoredMetadata,
};
pub use observation::{
    ReceiverCompletionOutcome, ReceiverCompletionRequest, ReceiverLaunchObservation,
    ReceiverNonterminalObservationPhase, ReceiverObservation, ReceiverObservationSet,
};
pub use work_summary::{ReceiverWorkPhase, ReceiverWorkSummary};
