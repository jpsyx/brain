//! The injected v2 sync engine and the TUI's frontend lease on it.

use anyhow::Result;
use brain_sync::client::{ConflictList, RequestArgs, RequestKind, Status};

use super::AppServices;
use crate::tui::sync_engine::{SyncEngine, SyncHold, SystemSyncEngine};
use crate::workspace::WorkspaceContext;

/// One owner for the engine, whether startup bound it, and the lease taken
/// from it, so a lease never outlives or bypasses the engine that issued it.
pub(super) struct SyncEngineService {
    engine: Box<dyn SyncEngine>,
    bound: bool,
    lease: Option<Box<dyn SyncHold>>,
}

impl SyncEngineService {
    pub(super) fn system() -> Self {
        Self {
            engine: Box::new(SystemSyncEngine),
            bound: false,
            lease: None,
        }
    }
}

impl AppServices {
    /// True once startup found the workspace on protocol 2.
    #[must_use]
    pub(crate) const fn sync_engine_bound(&self) -> bool {
        self.sync_engine.bound
    }

    pub(crate) const fn bind_sync_engine(&mut self) {
        self.sync_engine.bound = true;
    }

    /// Holds the runner open for the rest of the session.
    pub(crate) fn hold_sync_lease(&mut self, workspace: &WorkspaceContext) -> Result<()> {
        self.sync_engine.lease = Some(self.sync_engine.engine.hold(workspace)?);
        Ok(())
    }

    /// Ends the hold, if any. Starts nothing and waits for nothing.
    pub(crate) fn release_sync_lease(&mut self) -> bool {
        self.sync_engine.lease.take().is_some()
    }

    pub(crate) fn submit_sync(
        &self,
        workspace: &WorkspaceContext,
        kind: RequestKind,
        args: &RequestArgs,
    ) -> Result<()> {
        self.sync_engine.engine.submit(workspace, kind, args)
    }

    pub(crate) fn sync_engine_status(&self, workspace: &WorkspaceContext) -> Result<Status> {
        self.sync_engine.engine.status(workspace)
    }

    pub(crate) fn sync_conflicts(&self, workspace: &WorkspaceContext) -> Result<ConflictList> {
        self.sync_engine.engine.conflicts(workspace)
    }

    pub(crate) fn protect_from_sync(
        &self,
        workspace: &WorkspaceContext,
        path: &brain_sync::RelPath,
    ) -> Result<()> {
        self.sync_engine.engine.protect(workspace, path)
    }

    pub(crate) fn unprotect_from_sync(
        &self,
        workspace: &WorkspaceContext,
        path: &brain_sync::RelPath,
    ) -> Result<usize> {
        self.sync_engine.engine.unprotect(workspace, path)
    }

    #[cfg(test)]
    pub(crate) fn replace_sync_engine(&mut self, engine: Box<dyn SyncEngine>) {
        self.sync_engine.engine = engine;
    }
}
