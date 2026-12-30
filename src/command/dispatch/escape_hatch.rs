//! Pre-guard escape-hatch predicates and top-level dispatch exit outcomes.

use crate::cli::{Cli, Cmd};

/// What the top-level binary should do after command dispatch returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchOutcome {
    Completed,
    RestartTui,
}

/// Returns whether a command remains usable while breaking migrations are
/// pending on older running Brain TUIs.
#[must_use]
pub fn is_pre_guard_escape_hatch(cli: &Cli) -> bool {
    matches!(
        &cli.command,
        Some(
            Cmd::Killall
                | Cmd::Server(crate::cli::ServerArgs {
                    action: crate::cli::ServerAction::Status { .. },
                })
        )
    )
}

/// Whether `brain server status` should bypass startup migrations and run
/// read-only directly.
///
/// Bypasses when breaking migrations are pending or an active installer holds
/// `startup.lock`. When neither condition holds, `server status` runs ordinary
/// startup reconciliation so healthy machines stay self-healing.
#[must_use]
pub const fn should_bypass_startup_for_status(
    has_pending_migration: bool,
    guard_acquired: bool,
) -> bool {
    has_pending_migration || !guard_acquired
}
