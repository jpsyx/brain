//! The injected v2 sync engine and the TUI's frontend lease on it.

use anyhow::Result;
use brain_sync::client::{ConflictList, RequestArgs, RequestKind, Status};

use super::AppServices;
use crate::workspace::WorkspaceContext;

impl AppServices {
    /// True once startup found the workspace on protocol 2.
    #[must_use]
    pub(crate) const fn sync_engine_bound(&self) -> bool {
        self.sync_engine_bound
    }

    pub(crate) const fn bind_sync_engine(&mut self) {
        self.sync_engine_bound = true;
    }

    /// Holds the runner open for the rest of the session.
    pub(crate) fn hold_sync_lease(&mut self, workspace: &WorkspaceContext) -> Result<()> {
        self.sync_lease = Some(self.sync_engine.hold(workspace)?);
        Ok(())
    }

    /// Ends the hold, if any. Starts nothing and waits for nothing.
    pub(crate) fn release_sync_lease(&mut self) -> bool {
        self.sync_lease.take().is_some()
    }

    pub(crate) fn submit_sync(
        &self,
        workspace: &WorkspaceContext,
        kind: RequestKind,
        args: &RequestArgs,
    ) -> Result<()> {
        self.sync_engine.submit(workspace, kind, args)
    }

    pub(crate) fn sync_engine_status(&self, workspace: &WorkspaceContext) -> Result<Status> {
        self.sync_engine.status(workspace)
    }

    pub(crate) fn sync_conflicts(&self, workspace: &WorkspaceContext) -> Result<ConflictList> {
        self.sync_engine.conflicts(workspace)
    }

    pub(crate) fn protect_from_sync(
        &self,
        workspace: &WorkspaceContext,
        path: &brain_sync::RelPath,
    ) -> Result<()> {
        self.sync_engine.protect(workspace, path)
    }

    pub(crate) fn unprotect_from_sync(
        &self,
        workspace: &WorkspaceContext,
        path: &brain_sync::RelPath,
    ) -> Result<usize> {
        self.sync_engine.unprotect(workspace, path)
    }

    #[cfg(test)]
    pub(crate) fn replace_sync_engine(
        &mut self,
        engine: Box<dyn crate::tui::sync_engine::SyncEngine>,
    ) {
        self.sync_engine = engine;
    }
}
