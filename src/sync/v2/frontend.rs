//! A frontend's hold on the runner.
//!
//! Plan unit M5.1: while a TUI holds a [`Lease`], its workspace's runner
//! does not exit when idle.

use anyhow::Result;
use brain_sync::client::{FrontendLease, hold_open_with_log};

use crate::workspace::WorkspaceContext;

/// Keeps `workspace`'s runner alive while it lives. Dropping it ends the
/// hold and waits for nothing but its heartbeat thread.
pub struct Lease {
    _lease: FrontendLease,
}

impl Lease {
    /// Holds `workspace`'s runner open. Starts no runner.
    ///
    /// # Errors
    ///
    /// When the ledger cannot be opened or the heartbeat cannot start.
    pub fn hold(workspace: &WorkspaceContext) -> Result<Self> {
        let lease = hold_open_with_log(
            &super::client::state_dir(workspace),
            &super::log_sink(),
        )
        .inspect_err(|error| {
            crate::logging::log(format!(
                "sync v2 frontend: holding the runner of {} open failed: {error:#}",
                workspace.name().as_str()
            ));
        })?;
        crate::logging::log(format!(
            "sync v2 frontend: holding the runner of {} open",
            workspace.name().as_str()
        ));
        Ok(Self { _lease: lease })
    }
}

#[cfg(test)]
mod tests {
    use brain_sync::ledger::Board;

    use super::*;

    #[test]
    fn a_lease_is_a_live_frontend_until_dropped() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = WorkspaceContext::new(
            home.path(),
            crate::workspace::WorkspaceId::new(),
            crate::workspace::WorkspaceName::parse("family").expect("a name"),
            &home.path().join("family"),
            "pablo",
            home.path(),
        )
        .expect("a context");
        let state = super::super::client::state_dir(&workspace);

        let lease = Lease::hold(&workspace).expect("a lease");
        let board = Board::open(&state).expect("the ledger");
        assert_eq!(board.live_frontends(0).expect("frontends"), 1);

        drop(lease);
        assert_eq!(board.live_frontends(0).expect("frontends"), 0);
    }
}
