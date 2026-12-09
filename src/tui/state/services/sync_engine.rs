//! The injected v2 sync engine and the TUI's frontend lease on it.

use std::time::{Instant, SystemTime};

use anyhow::Result;
use brain_sync::client::{
    ConflictList, RequestArgs, RequestId, RequestKind, RequestOutcome, Status,
};

use super::AppServices;
use crate::tui::sync_engine::{
    LegacyRequest, Outgoing, RegistrySyncModeSource, Routing, SyncEngine, SyncHold, SyncMode,
    SyncModeSource, SystemSyncEngine,
};
use crate::workspace::{CommandContext, WorkspaceContext};

/// One owner for the engine, the routing and the lease taken from it, so a
/// lease never outlives or bypasses the engine that issued it.
pub(super) struct SyncEngineService {
    engine: Box<dyn SyncEngine>,
    /// Where the TUI routes sync (M7.6 B2).
    routing: Routing,
    /// A legacy request the runtime has not applied yet.
    legacy_request: Option<LegacyRequest>,
    /// Where the workspace's binding is read (M7.6 B2).
    mode_source: Box<dyn SyncModeSource>,
    /// When the binding may be read again.
    mode_check_at: Option<Instant>,
    lease: Option<Box<dyn SyncHold>>,
    /// The task tables' modification times at the last status read.
    tables: Option<TableStamp>,
    /// A task-table edit made while no runner was alive to see it.
    edited: bool,
    /// When the TUI last asked for a runner because none was alive.
    restart_asked: Option<Instant>,
}

/// The modification times of `tasks.csv` and `habits.csv`.
type TableStamp = [Option<SystemTime>; 2];

impl SyncEngineService {
    pub(super) fn system() -> Self {
        Self {
            engine: Box::new(SystemSyncEngine),
            routing: Routing::Steady(SyncMode::Off),
            legacy_request: None,
            mode_source: Box::new(RegistrySyncModeSource::default()),
            mode_check_at: None,
            lease: None,
            tables: None,
            edited: false,
            restart_asked: None,
        }
    }
}

impl AppServices {
    /// True while the TUI routes sync to the engine.
    #[must_use]
    pub(crate) const fn sync_engine_bound(&self) -> bool {
        matches!(self.sync_engine.routing, Routing::Steady(SyncMode::Engine))
    }

    /// The engine a drain waits on, while one does: nothing starts or
    /// syncs meanwhile.
    #[must_use]
    pub(crate) const fn sync_drain(&self) -> Option<Outgoing> {
        match self.sync_engine.routing {
            Routing::Draining { outgoing, .. } => Some(outgoing),
            Routing::Steady(_) => None,
        }
    }

    pub(crate) const fn bind_sync_engine(&mut self) {
        self.sync_engine.routing = Routing::Steady(SyncMode::Engine);
    }

    #[must_use]
    pub(crate) const fn sync_routing(&self) -> Routing {
        self.sync_engine.routing
    }

    pub(crate) const fn set_sync_routing(&mut self, routing: Routing) {
        self.sync_engine.routing = routing;
    }

    /// Leaves `request` for the runtime, which owns the legacy handles.
    pub(crate) const fn request_legacy(&mut self, request: LegacyRequest) {
        self.sync_engine.legacy_request = Some(request);
    }

    pub(crate) const fn take_legacy_request(&mut self) -> Option<LegacyRequest> {
        self.sync_engine.legacy_request.take()
    }

    /// The workspace's binding when it changed since the last answer; `None`
    /// when it did not, or cannot be read.
    pub(crate) fn read_sync_mode(&mut self, command: &CommandContext) -> Option<SyncMode> {
        self.sync_engine
            .mode_source
            .read(command.registry_store.path(), &command.workspace)
    }

    /// True when the binding may be read again (at most every `STATUS_POLL`).
    pub(crate) fn sync_mode_check_due(&self, now: Instant) -> bool {
        self.sync_engine.mode_check_at.is_none_or(|at| now >= at)
    }

    pub(crate) const fn schedule_sync_mode_check(&mut self, at: Instant) {
        self.sync_engine.mode_check_at = Some(at);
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
        self.submit_sync_request(workspace, kind, args).map(|_| ())
    }

    /// [`Self::submit_sync`], returning the request to follow.
    pub(crate) fn submit_sync_request(
        &self,
        workspace: &WorkspaceContext,
        kind: RequestKind,
        args: &RequestArgs,
    ) -> Result<RequestId> {
        self.sync_engine.engine.submit(workspace, kind, args)
    }

    /// How request `id` ended, or `None` while it waits.
    pub(crate) fn sync_request_outcome(
        &self,
        workspace: &WorkspaceContext,
        id: RequestId,
    ) -> Result<Option<RequestOutcome>> {
        self.sync_engine.engine.outcome(workspace, id)
    }

    /// Records the task tables' `stamp` and whether `runner_alive`, and
    /// returns whether a task-table edit waits for a runner: set when the
    /// stamp moved while none was alive, cleared once one is.
    pub(crate) fn note_task_tables(&mut self, stamp: TableStamp, runner_alive: bool) -> bool {
        let service = &mut self.sync_engine;
        let moved = service.tables.is_some_and(|seen| seen != stamp);
        service.tables = Some(stamp);
        service.edited = !runner_alive && (service.edited || moved);
        service.edited
    }

    /// When the TUI last asked for a runner because none was alive.
    pub(crate) const fn sync_restart_asked(&self) -> Option<Instant> {
        self.sync_engine.restart_asked
    }

    pub(crate) const fn record_sync_restart(&mut self, at: Instant) {
        self.sync_engine.restart_asked = Some(at);
    }

    pub(crate) fn sync_engine_status(&self, workspace: &WorkspaceContext) -> Result<Status> {
        self.sync_engine.engine.status(workspace)
    }

    /// One stop request for the runner; never waits for it to go.
    pub(crate) fn ask_sync_runner_to_stop(&self, workspace: &WorkspaceContext) -> Result<bool> {
        self.sync_engine.engine.ask_stop(workspace)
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

    #[cfg(test)]
    pub(crate) fn replace_sync_mode_source(&mut self, source: Box<dyn SyncModeSource>) {
        self.sync_engine.mode_source = source;
    }
}
