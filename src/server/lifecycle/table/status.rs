//! Immutable lease-table projections for lifecycle status commands.

use std::time::Instant;

use super::LeaseTable;
use crate::server::lifecycle::LiveTui;
use crate::workspace::WorkspaceId;

/// Non-mutating projection of process and exact-workspace lease state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LeaseStatusView {
    pub(crate) live_leases: usize,
    /// Whether the workspace gets new messages, unlike [`LiveTui::receiver_enabled`].
    pub(crate) receiver_enabled: Option<bool>,
}

impl LeaseTable {
    /// Every registered TUI. A background lease has none.
    #[must_use]
    pub(crate) fn live_tuis(&self, now: Instant) -> Vec<LiveTui> {
        let mut tuis = self
            .live
            .values()
            .filter(|lease| lease.expires_at > now)
            .filter_map(|lease| {
                Some(LiveTui {
                    tui_id: lease.tui_id?,
                    workspace_id: lease.workspace_id,
                    workspace_name: lease.canonical_name.to_string(),
                    tui_pid: lease.tui_pid,
                    receiver_enabled: lease.receiver_enabled,
                    accepting: lease.receiver_enabled && !lease.draining,
                })
            })
            .collect::<Vec<_>>();
        tuis.sort_by(|left, right| left.workspace_name.cmp(&right.workspace_name));
        tuis
    }

    /// Observe unexpired leases without pruning or advancing lifecycle state.
    #[must_use]
    pub(crate) fn status_view(&self, workspace_id: WorkspaceId, now: Instant) -> LeaseStatusView {
        LeaseStatusView {
            live_leases: self.live_tui_count_at(now),
            receiver_enabled: self
                .live
                .get(&workspace_id)
                .filter(|lease| lease.expires_at > now)
                .map(|lease| lease.receiver_enabled && !lease.draining),
        }
    }

    /// Count only live leases owned by actual brain TUI processes.
    #[must_use]
    pub(crate) fn live_tui_count_at(&self, now: Instant) -> usize {
        self.live
            .values()
            .filter(|lease| lease.expires_at > now && lease.tui_pid != 0)
            .count()
    }

    /// Count unexpired background leases (such as an active `brain habits` server).
    #[must_use]
    pub(crate) fn live_background_count_at(&self, now: Instant) -> usize {
        self.live
            .values()
            .filter(|lease| lease.expires_at > now && lease.tui_pid == 0)
            .count()
    }
}
