//! The sync commands for a workspace on protocol 2.
//!
//! Plan units M5.1 to M5.3. `brain sync`, `status`, `repair` and
//! `brain check` (M5.2) ask the workspace's runner through durable requests
//! and read its status; none of them becomes the runner (C15). Setup and
//! the conflict commands arrive in M5.3 and M5.9.

mod check;
mod narrate;
mod repair;
mod status;
mod sync;

use anyhow::{Result, bail};

use crate::cli::{SyncAction, SyncArgs};
use crate::sync::config::SyncConfig;
use crate::workspace::CommandContext;

pub use check::run as check;

/// Runs one `brain sync` invocation for a protocol 2 workspace, or the
/// hidden runner subcommand for any workspace.
///
/// # Errors
///
/// When the runner fails, a request fails, or the command is not served
/// under protocol 2 yet.
pub fn run(args: &SyncArgs, command: &CommandContext, sync: &SyncConfig) -> Result<()> {
    let workspace = &command.workspace;
    match &args.action {
        Some(SyncAction::Runner) => super::runner::run(workspace, sync),
        None => sync::run(workspace, &sync::Ask::from_flags(args)?, args.if_idle),
        Some(SyncAction::Status) => status::run(workspace),
        Some(SyncAction::Repair) => repair::run(workspace, args),
        Some(SyncAction::Init) => {
            let theme = crate::theme::Theme::active();
            eprintln!(
                "{}",
                theme.warning(
                    "The sync command `init` was renamed to `repair`; running repair now."
                )
            );
            repair::run(workspace, args)
        }
        Some(
            SyncAction::Setup { .. } | SyncAction::Conflicts { .. } | SyncAction::Resolve { .. },
        ) => {
            bail!(
                "{} syncs with the new engine (protocol 2), which does not serve this sync command yet",
                workspace.name().as_str()
            )
        }
    }
}
