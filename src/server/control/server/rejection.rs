//! What the server logs about a control request that it refused.

use crate::ownership::schema::RecordError;
use crate::server::lifecycle::LeaseError;

pub(super) fn log(op: &str, error: &anyhow::Error) {
    crate::logging::log(format!(
        "shared-server control rejected op={op} {}",
        describe(error)
    ));
}

/// A refusal by the lease table has a fixed reason, because its fields are IDs.
///
/// Of any other error this is only the message the TUI gets. That message says
/// that the ownership record is damaged or busy, and the record error's `Debug`
/// form says why. No other cause is logged, because those name files in the
/// workspace.
pub(super) fn describe(error: &anyhow::Error) -> String {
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
