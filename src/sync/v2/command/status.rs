//! `brain sync status` under protocol 2 (plan unit M5.2): the runner's
//! status, read-only. It starts no runner and creates no file.

use anyhow::Result;
use brain_sync::{Clock as _, SystemClock};

use crate::sync::v2::{client, status};
use crate::theme::Theme;
use crate::workspace::WorkspaceContext;

/// Prints `workspace`'s sync status.
///
/// # Errors
///
/// When the ledger exists and cannot be read.
pub fn run(workspace: &WorkspaceContext) -> Result<()> {
    crate::logging::log("sync status (protocol 2)");
    let current = client::status(workspace)?;
    print!(
        "{}",
        status::render(
            workspace.name().as_str(),
            &current,
            SystemClock.now_ms(),
            Theme::active()
        )
    );
    Ok(())
}
