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
    if !super::engine_active(sync) && asks_the_runner(args.action.as_ref()) {
        crate::logging::log("sync v2: refused; sync is switched off");
        anyhow::bail!(
            "sync is switched off for {} (its sync block says `enabled` is false); run `{}` to switch it back on",
            workspace.name().as_str(),
            crate::workspace::suggest("sync setup")
        );
    }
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
            losers,
            ..
        }) => conflicts::dismiss(
            workspace,
            path.as_deref(),
            *all,
            cell,
            winner.as_deref(),
            losers,
        ),
        Some(SyncAction::Restore {
            path,
            revision,
            cell,
            winner,
            losers,
        }) => conflicts::restore(
            workspace,
            path.as_deref(),
            revision.as_deref(),
            cell,
            winner.as_deref(),
            losers,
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

/// True when `action` records a request for the runner. A workspace whose
/// sync is switched off refuses these, since no runner would serve them;
/// status, setup, the JSON conflict list and editor leases still work.
fn asks_the_runner(action: Option<&SyncAction>) -> bool {
    !matches!(
        action,
        Some(
            SyncAction::Status
                | SyncAction::Setup { .. }
                | SyncAction::Runner
                | SyncAction::Protect { .. }
                | SyncAction::Unprotect { .. }
                | SyncAction::Conflicts { json: true, .. }
        )
    )
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;

    use super::*;

    fn action(argv: &[&str]) -> Option<SyncAction> {
        let cli = crate::cli::Cli::try_parse_from(argv).expect("parsed");
        let Some(crate::cli::Cmd::Sync(sync)) = cli.command else {
            panic!("expected a sync command");
        };
        sync.action
    }

    #[test]
    fn a_switched_off_workspace_refuses_every_command_that_asks_the_runner() {
        for argv in [
            &["brain", "sync"][..],
            &["brain", "sync", "repair"],
            &["brain", "sync", "conflicts"],
            &["brain", "sync", "conflicts", "--dismiss", "--all"],
            &["brain", "sync", "restore", "a.md"],
        ] {
            assert!(asks_the_runner(action(argv).as_ref()), "{argv:?}");
        }
        for argv in [
            &["brain", "sync", "status"][..],
            &["brain", "sync", "setup"],
            &["brain", "sync", "conflicts", "--json"],
            &["brain", "sync", "__runner"],
        ] {
            assert!(!asks_the_runner(action(argv).as_ref()), "{argv:?}");
        }
    }
}
