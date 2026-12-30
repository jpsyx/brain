//! What the server logs about a control request that it refused.

use crate::ownership::schema::RecordError;
use crate::server::control::ControlResponse;
use crate::server::lifecycle::LeaseError;

/// Log the refusal of one request and answer it.
pub(super) fn refuse(op: &str, error: &anyhow::Error) -> ControlResponse {
    log(op, &describe(error));
    ControlResponse::Rejected {
        message: error.to_string(),
    }
}

/// The request was meant for a server that ran before this one.
pub(super) fn stale_generation(op: &str) -> ControlResponse {
    log(op, "reason=stale-generation");
    ControlResponse::StaleGeneration
}

/// The connection's time ended before the request could be applied.
pub(super) fn deadline(op: &str) -> ControlResponse {
    log(op, "reason=deadline");
    ControlResponse::Rejected {
        message: "shared-server control request deadline elapsed".to_owned(),
    }
}

fn log(op: &str, reason: &str) {
    crate::logging::log(format!("shared-server control rejected op={op} {reason}"));
}

/// A refusal by the lease table has a fixed reason, because its fields are IDs.
///
/// Of any other error this is only the message the TUI gets. That message says
/// that the ownership record is damaged or busy, and the record error's `Debug`
/// form says why. No other cause is logged, because those name files in the
/// workspace.
fn describe(error: &anyhow::Error) -> String {
    if let Some(refused) = error.downcast_ref::<LeaseError>() {
        return format!("reason={}", refused.reason());
    }
    let record = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<RecordError>())
        .map(|cause| format!(" record={cause:?}"))
        .unwrap_or_default();
    format!("reason=error detail={error}{record}")
}
