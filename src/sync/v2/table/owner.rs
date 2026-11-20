//! The task-store lock every adapter write runs under.

use std::time::Duration;

use brain_sync::table::TableError;

use crate::tasks::store_lock::{TaskStoreOwner, is_contention};
use crate::workspace::WorkspaceContext;

/// Owns `workspace`'s task store. Another owner past `timeout` is `Busy`.
pub(super) fn own(
    workspace: &WorkspaceContext,
    timeout: Duration,
) -> Result<TaskStoreOwner, TableError> {
    TaskStoreOwner::acquire_within(workspace, timeout).map_err(|error| {
        if is_contention(&error) {
            TableError::Busy
        } else {
            TableError::Io(std::io::Error::other(format!("{error:#}")))
        }
    })
}
