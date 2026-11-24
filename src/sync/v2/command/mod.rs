//! The sync commands for a workspace on protocol 2.
//!
//! Plan units M5.1 to M5.3. `brain sync`, `status`, `repair` and
//! `brain check` (M5.2) ask the workspace's runner through durable requests
//! and read its status; none of them becomes the runner (C15). The conflict
//! commands (M5.3) list from the read-only ledger and ask the runner to
//! restore or dismiss. `protect` and `unprotect` (M5.8) write editor
//! leases. Setup (M5.9) creates or joins the store through the runner.

mod check;
pub mod conflicts;
mod narrate;
mod protect;
mod repair;
pub mod setup;
mod status;
mod sync;

use anyhow::Result;

use crate::cli::{SyncAction, SyncArgs};
use crate::sync::config::SyncConfig;
use crate::workspace::CommandContext;

pub use check::run as check;

/// Runs one `brain sync` invocation for a protocol 2 workspace, or the
/// hidden runner subcommand for any workspace.
///
/// # Errors
///
/// When the runner fails, a request fails, or setup could not create or
/// join the store.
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
        Some(SyncAction::Conflicts {
            json,
            dismiss: false,
            path,
            cell,
            ..
        }) => conflicts::list(workspace, *json, path.as_deref(), cell),
        Some(SyncAction::Conflicts {
            dismiss: true,
            all,
            path,
            cell,
            winner,
            ..
        }) => conflicts::dismiss(
            workspace,
            path.as_deref(),
            *all,
            cell,
            winner.as_deref(),
        ),
        Some(SyncAction::Restore {
            path,
            revision,
            cell,
            winner,
        }) => conflicts::restore(
            workspace,
            path.as_deref(),
            revision.as_deref(),
            cell,
            winner.as_deref(),
        ),
        Some(SyncAction::Resolve { originals }) => conflicts::resolve(workspace, originals),
        Some(SyncAction::Protect { path, owner_pid }) => {
            protect::protect(workspace, path.as_deref(), *owner_pid)
        }
        Some(SyncAction::Unprotect { path }) => protect::unprotect(workspace, path.as_deref()),
        Some(SyncAction::Setup {
            adopt_workspace_id,
            credentials,
        }) => {
            crate::logging::log("sync setup");
            crate::sync::setup::run(command, adopt_workspace_id.as_deref(), credentials)
        }
    }
}
