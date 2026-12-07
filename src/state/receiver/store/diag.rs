//! Compact content-free diagnostics for the durable receiver store.
//!
//! Blocked-queue logging is edge-triggered: one record when a workspace
//! enters a blocked state or the reason changes, one when it clears, and
//! nothing while the queue stays empty or steadily blocked.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Why a receiver claim could not proceed. Never carries job content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum BlockedReason {
    ReadyRestart,
    LiveClaim,
    RecoveryHead,
    PostSpawnState,
    LeaseMiss,
    NotHead,
    MissingJob,
    NotDue,
    Expired,
    CleanupPending,
    CasMiss,
}

impl BlockedReason {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ReadyRestart => "ready-restart",
            Self::LiveClaim => "live-claim",
            Self::RecoveryHead => "recovery-head",
            Self::PostSpawnState => "post-spawn-state",
            Self::LeaseMiss => "lease-miss",
            Self::NotHead => "not-head",
            Self::MissingJob => "missing-job",
            Self::NotDue => "not-due",
            Self::Expired => "expired",
            Self::CleanupPending => "cleanup-pending",
            Self::CasMiss => "cas-miss",
        }
    }
}

/// Pure edge-trigger tracker keyed by workspace and claim site, so the
/// `claim-next` and `claim-recovery` ticks never clear each other's edge.
#[derive(Debug, Default)]
pub(crate) struct BlockedTracker {
    seen: HashMap<(String, &'static str), BlockedReason>,
}

impl BlockedTracker {
    /// Record a blocked observation. Returns true only on entry or change.
    pub(crate) fn note_blocked(
        &mut self,
        workspace: &str,
        site: &'static str,
        reason: BlockedReason,
    ) -> bool {
        let key = (workspace.to_owned(), site);
        if self.seen.get(&key) == Some(&reason) {
            return false;
        }
        self.seen.insert(key, reason);
        true
    }

    /// Record that the queue is clear. Returns true only if it was blocked.
    pub(crate) fn note_clear(&mut self, workspace: &str, site: &'static str) -> bool {
        self.seen.remove(&(workspace.to_owned(), site)).is_some()
    }
}

fn tracker() -> &'static Mutex<BlockedTracker> {
    static TRACKER: OnceLock<Mutex<BlockedTracker>> = OnceLock::new();
    TRACKER.get_or_init(|| Mutex::new(BlockedTracker::default()))
}

/// Log a blocked queue once per (workspace, site, reason) transition.
pub(crate) fn log_blocked_once(workspace: &str, site: &'static str, reason: BlockedReason) {
    let should_log = tracker()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .note_blocked(workspace, site, reason);
    if should_log {
        crate::logging::log(format!(
            "receiver queue blocked site={site} reason={}",
            reason.as_str()
        ));
    }
}

/// Log once when a previously blocked queue becomes claimable or empty.
pub(crate) fn log_unblocked(workspace: &str, site: &'static str) {
    let was_blocked = tracker()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .note_clear(workspace, site);
    if was_blocked {
        crate::logging::log(format!("receiver queue unblocked site={site}"));
    }
}

/// One-line diagnostic for a rejected durable transition.
pub(crate) fn log_rejected(site: &str, reason: &str) {
    crate::logging::log(format!(
        "receiver store rejected site={site} reason={reason}"
    ));
}

/// One-line diagnostic for a durable error, with its full cause chain.
pub(crate) fn log_failed(site: &str, error: &anyhow::Error) {
    crate::logging::log(format!(
        "receiver store failed site={site} detail={}",
        crate::logging::format_error_chain(error.as_ref())
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_tracker_logs_once_per_transition_and_never_when_empty() {
        let mut tracker = BlockedTracker::default();
        assert!(
            !tracker.note_clear("ws-a", "claim-next"),
            "empty queue must stay silent"
        );
        assert!(tracker.note_blocked("ws-a", "claim-next", BlockedReason::LiveClaim));
        assert!(!tracker.note_blocked("ws-a", "claim-next", BlockedReason::LiveClaim));
        assert!(!tracker.note_blocked("ws-a", "claim-next", BlockedReason::LiveClaim));
        assert!(
            tracker.note_blocked("ws-a", "claim-next", BlockedReason::ReadyRestart),
            "a reason change is a new edge"
        );
        assert!(
            tracker.note_blocked("ws-b", "claim-next", BlockedReason::ReadyRestart),
            "workspaces are tracked independently"
        );
        assert!(tracker.note_clear("ws-a", "claim-next"));
        assert!(
            !tracker.note_clear("ws-a", "claim-next"),
            "clear is also edge-triggered"
        );
        assert!(
            tracker.note_blocked("ws-a", "claim-next", BlockedReason::ReadyRestart),
            "re-entry after clearing logs again"
        );
    }

    #[test]
    fn alternating_claim_sites_on_one_workspace_do_not_ping_pong() {
        let mut tracker = BlockedTracker::default();
        let mut emitted = 0;
        for _ in 0..20 {
            if tracker.note_blocked("ws-a", "claim-next", BlockedReason::ReadyRestart) {
                emitted += 1;
            }
            if tracker.note_blocked("ws-a", "claim-recovery", BlockedReason::NotDue) {
                emitted += 1;
            }
            // A clear at a third site name must not clear either edge; the
            // steady recovery NotDue above must also stay silent.
            if tracker.note_clear("ws-a", "other-site") {
                emitted += 1;
            }
        }
        assert_eq!(emitted, 2, "exactly one edge per site: {emitted}");
        assert!(tracker.note_clear("ws-a", "claim-recovery"));
        assert!(
            !tracker.note_blocked("ws-a", "claim-next", BlockedReason::ReadyRestart),
            "clearing claim-recovery must not clear claim-next"
        );
        assert!(tracker.note_clear("ws-a", "claim-next"));
    }
}
