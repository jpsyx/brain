//! `brain sync` for a workspace on protocol 2.
//!
//! Plan units M5.1 to M5.3.
//!
//! M5.1 serves only the hidden runner subcommand; the user-facing commands
//! arrive in M5.2.

use anyhow::{Result, bail};

use crate::cli::{SyncAction, SyncArgs};
use crate::sync::config::SyncConfig;
use crate::workspace::CommandContext;

/// Runs one `brain sync` invocation for a protocol 2 workspace, or the
/// hidden runner subcommand for any workspace.
///
/// # Errors
///
/// When the runner fails, or the command is not served under protocol 2.
pub fn run(args: &SyncArgs, command: &CommandContext, sync: &SyncConfig) -> Result<()> {
    match &args.action {
        Some(SyncAction::Runner) => super::runner::run(&command.workspace, sync),
        _ => bail!(
            "{} syncs with the new engine (protocol 2), which does not serve this sync command yet",
            command.workspace.name().as_str()
        ),
    }
}
