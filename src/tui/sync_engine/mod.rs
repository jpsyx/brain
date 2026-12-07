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
use brain_sync::client::{
    ConflictList, RequestArgs, RequestId, RequestKind, RequestOutcome, Status,
};

use crate::workspace::WorkspaceContext;

/// How often the footer reads a v2 status.
pub(crate) const STATUS_POLL: std::time::Duration = std::time::Duration::from_millis(500);

/// The last error each polled reader logged, so a status read that keeps
/// failing at the 500 ms poll logs once per distinct error, not per tick.
static POLLED_ERRORS: std::sync::Mutex<std::collections::BTreeMap<&'static str, String>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Log `error` for the polled reader `scope`, unless that exact error was
/// the last one it logged.
pub(crate) fn log_polled_error(scope: &'static str, error: &str) {
    let mut errors = POLLED_ERRORS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if errors.get(scope).map(String::as_str) != Some(error) {
        crate::logging::log(format!("sync v2 {scope}: {error}"));
        errors.insert(scope, error.to_owned());
    }
}

/// Note that the polled reader `scope` read cleanly again, logging the
/// recovery when it had been failing.
pub(crate) fn note_polled_ok(scope: &'static str) {
    let mut errors = POLLED_ERRORS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if errors.remove(scope).is_some() {
        crate::logging::log(format!("sync v2 {scope}: reading again after the error"));
    }
}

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
    fn outcome(
        &self,
        workspace: &WorkspaceContext,
        id: RequestId,
    ) -> Result<Option<RequestOutcome>>;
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

#[cfg(test)]
mod tests {
    use super::{log_polled_error, note_polled_ok};

    #[test]
    fn polled_errors_log_once_per_distinct_error_and_once_on_recovery() {
        let logs = crate::logging::capture_logs(|| {
            log_polled_error("behavioral-poll-scope", "registry unreadable");
            log_polled_error("behavioral-poll-scope", "registry unreadable");
            log_polled_error("behavioral-poll-scope", "registry unreadable");
            log_polled_error("behavioral-poll-scope", "status file torn");
            note_polled_ok("behavioral-poll-scope");
            note_polled_ok("behavioral-poll-scope");
            log_polled_error("behavioral-poll-scope", "registry unreadable");
        });
        assert_eq!(logs.len(), 4, "{logs:?}");
        assert!(logs[0].contains("registry unreadable"), "{logs:?}");
        assert!(logs[1].contains("status file torn"), "{logs:?}");
        assert!(logs[2].contains("reading again"), "{logs:?}");
        assert!(logs[3].contains("registry unreadable"), "{logs:?}");
    }
}
