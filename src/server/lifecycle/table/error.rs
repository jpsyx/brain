//! Rejected lease-table transitions.

use std::error::Error;
use std::fmt::{Display, Formatter};

use crate::server::lifecycle::{IngressId, LeaseId};
use crate::workspace::WorkspaceId;

/// A rejected lease state transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseError {
    /// A different live workspace already owns the lease ID.
    LeaseAlreadyLeased { lease_id: LeaseId },
    /// A different live lease already owns the workspace.
    WorkspaceAlreadyLeased { workspace_id: WorkspaceId },
    /// A different live lease already owns the ingress.
    IngressAlreadyLeased { ingress_id: IngressId },
    /// A previously known ingress belongs to another workspace.
    IngressAlreadyKnown { ingress_id: IngressId },
    /// A workspace attempted to change its stable ingress identity.
    WorkspaceIngressMismatch { workspace_id: WorkspaceId },
    /// Registration supplied a lease whose deadline is already elapsed.
    LeaseExpired { lease_id: LeaseId },
    /// A heartbeat or update named no live lease.
    LeaseNotLive { lease_id: LeaseId },
    /// Renewing a deadline exceeded the monotonic clock range.
    ExpiryOverflow,
    /// A workspace authority incarnation counter exhausted its range.
    AuthorityRevisionOverflow,
}

impl LeaseError {
    /// What a log line calls this refusal.
    #[must_use]
    pub const fn reason(&self) -> &'static str {
        match self {
            Self::LeaseAlreadyLeased { .. } => "lease-already-leased",
            Self::WorkspaceAlreadyLeased { .. } => "workspace-already-leased",
            Self::IngressAlreadyLeased { .. } => "ingress-already-leased",
            Self::IngressAlreadyKnown { .. } => "ingress-already-known",
            Self::WorkspaceIngressMismatch { .. } => "workspace-ingress-mismatch",
            Self::LeaseExpired { .. } => "lease-expired",
            Self::LeaseNotLive { .. } => "lease-not-live",
            Self::ExpiryOverflow => "expiry-overflow",
            Self::AuthorityRevisionOverflow => "authority-revision-overflow",
        }
    }
}

/// Names no lease and no ingress: the server sends this text to the TUI, which
/// logs it.
impl Display for LeaseError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LeaseAlreadyLeased { .. } => {
                formatter.write_str("this lease already belongs to a live workspace")
            }
            Self::WorkspaceAlreadyLeased { workspace_id } => {
                write!(
                    formatter,
                    "workspace {workspace_id} already has a live lease"
                )
            }
            Self::IngressAlreadyLeased { .. } => {
                formatter.write_str("this ingress already has a live lease")
            }
            Self::IngressAlreadyKnown { .. } => {
                formatter.write_str("this ingress belongs to another workspace")
            }
            Self::WorkspaceIngressMismatch { workspace_id } => {
                write!(
                    formatter,
                    "workspace {workspace_id} cannot change its ingress ID"
                )
            }
            Self::LeaseExpired { .. } => formatter.write_str("this lease is already expired"),
            Self::LeaseNotLive { .. } => formatter.write_str("this lease is not live"),
            Self::ExpiryOverflow => {
                formatter.write_str("lease expiry exceeds the monotonic clock range")
            }
            Self::AuthorityRevisionOverflow => {
                formatter.write_str("workspace authority revision exceeds its range")
            }
        }
    }
}

impl Error for LeaseError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_names_no_lease_or_ingress_and_has_its_own_reason() {
        let lease_id = LeaseId::new();
        let ingress_id = IngressId::new();
        let workspace_id = WorkspaceId::new();
        let errors = [
            LeaseError::LeaseAlreadyLeased { lease_id },
            LeaseError::WorkspaceAlreadyLeased { workspace_id },
            LeaseError::IngressAlreadyLeased { ingress_id },
            LeaseError::IngressAlreadyKnown { ingress_id },
            LeaseError::WorkspaceIngressMismatch { workspace_id },
            LeaseError::LeaseExpired { lease_id },
            LeaseError::LeaseNotLive { lease_id },
            LeaseError::ExpiryOverflow,
            LeaseError::AuthorityRevisionOverflow,
        ];
        for error in errors {
            let text = error.to_string();
            assert!(!text.contains(&lease_id.to_string()), "{text}");
            assert!(!text.contains(&ingress_id.to_string()), "{text}");
        }
        let reasons: std::collections::BTreeSet<_> =
            errors.iter().map(LeaseError::reason).collect();
        assert_eq!(reasons.len(), errors.len());
    }
}
