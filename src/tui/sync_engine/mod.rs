//! The TUI's side of the v2 sync engine (plan unit M5.4, design 4.10 TUI
//! row): the injectable service the app calls, and the app's v2 actions.
//!
//! The runner owns every sync job. The TUI holds a frontend lease so the
//! runner stays up, submits durable requests, and reads the read-only status
//! and conflict list. Each of those returns at once, so the UI thread calls
//! them directly and nothing in the shell waits for a sync.

mod app;
mod follow;
mod mode;
mod protect;
mod receiver;
mod source;
pub(crate) mod view;

pub(crate) use mode::{LegacyRequest, Outgoing, Routing, SyncMode};
pub(crate) use source::{RegistrySyncModeSource, SyncModeSource};

use anyhow::Result;
use brain_sync::RelPath;
use brain_sync::client::{ConflictList, RequestArgs, RequestId, RequestKind, RequestOutcome, Status};

use crate::workspace::WorkspaceContext;

/// How often the footer reads a v2 status.
pub(crate) const STATUS_POLL: std::time::Duration = std::time::Duration::from_millis(500);

/// A held frontend lease; dropping it ends the hold.
pub(crate) trait SyncHold: Send {}

impl SyncHold for crate::sync::v2::frontend::Lease {}

/// What the TUI asks of a v2 workspace's runner. Every call returns without
/// waiting for a runner or a transfer.
pub(crate) trait SyncEngine: Send {
    /// Holds the runner open while the returned value lives.
    fn hold(&self, workspace: &WorkspaceContext) -> Result<Box<dyn SyncHold>>;
    /// Records a request and starts a runner when none is alive.
    fn submit(
        &self,
        workspace: &WorkspaceContext,
        kind: RequestKind,
        args: &RequestArgs,
    ) -> Result<RequestId>;
    /// How request `id` ended, or `None` while it waits. Never waits.
    fn outcome(&self, workspace: &WorkspaceContext, id: RequestId)
    -> Result<Option<RequestOutcome>>;
    /// The read-only status.
    fn status(&self, workspace: &WorkspaceContext) -> Result<Status>;
    /// Asks the runner to stop and returns at once; whether one was asked.
    fn ask_stop(&self, workspace: &WorkspaceContext) -> Result<bool>;
    /// The read-only conflict list.
    fn conflicts(&self, workspace: &WorkspaceContext) -> Result<ConflictList>;
    /// Protects `path` from sync replacement by hand (M5.8).
    fn protect(&self, workspace: &WorkspaceContext, path: &RelPath) -> Result<()>;
    /// Ends the manual protection of `path`; how many manual leases it had.
    fn unprotect(&self, workspace: &WorkspaceContext, path: &RelPath) -> Result<usize>;
}

/// The engine through `crate::sync::v2`.
pub(crate) struct SystemSyncEngine;

impl SyncEngine for SystemSyncEngine {
    fn hold(&self, workspace: &WorkspaceContext) -> Result<Box<dyn SyncHold>> {
        Ok(Box::new(crate::sync::v2::frontend::Lease::hold(workspace)?))
    }

    fn submit(
        &self,
        workspace: &WorkspaceContext,
        kind: RequestKind,
        args: &RequestArgs,
    ) -> Result<RequestId> {
        crate::sync::v2::client::submit(workspace, kind, args)
    }

    fn outcome(
        &self,
        workspace: &WorkspaceContext,
        id: RequestId,
    ) -> Result<Option<RequestOutcome>> {
        crate::sync::v2::client::outcome(workspace, id)
    }

    fn status(&self, workspace: &WorkspaceContext) -> Result<Status> {
        crate::sync::v2::client::status(workspace)
    }

    fn ask_stop(&self, workspace: &WorkspaceContext) -> Result<bool> {
        crate::sync::v2::client::ask_stop(workspace)
    }

    fn conflicts(&self, workspace: &WorkspaceContext) -> Result<ConflictList> {
        crate::sync::v2::client::conflicts(workspace)
    }

    fn protect(&self, workspace: &WorkspaceContext, path: &RelPath) -> Result<()> {
        crate::sync::v2::lease::protect(workspace, path, None).map(|_| ())
    }

    fn unprotect(&self, workspace: &WorkspaceContext, path: &RelPath) -> Result<usize> {
        crate::sync::v2::lease::unprotect(workspace, path)
    }
}
