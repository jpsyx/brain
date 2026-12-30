//! `brain server status`. Reads the ownership record and asks a running server.

use std::io::{IsTerminal as _, Write as _};

use anyhow::Result;

use crate::ownership::report::{Registered, ServerView, render};
use crate::server::control::{ServerClient, is_protocol_mismatch};
use crate::server::lifecycle::read_record;
use crate::theme::Theme;

pub(super) fn run(json: bool) -> Result<()> {
    let computer = super::release::computer()?;
    let registry = crate::startup_migration::active_registry_store(&computer.path);
    let registry = crate::workspace::RegistryStore::load_readable(registry.path()).ok();
    let receiver_enabled = |workspace_id: &str| {
        registry.as_ref().is_some_and(|registry| {
            registry.workspaces.values().any(|record| {
                record.receiver_enabled && record.workspace_id.to_string() == workspace_id
            })
        })
    };
    let report = computer.report(&server_view(&ServerClient::default()), &receiver_enabled);
    let text = if json {
        serde_json::to_string_pretty(&report)?
    } else {
        render(
            &report,
            report_theme(std::io::stdout().is_terminal(), Theme::active()),
        )
    };
    writeln!(std::io::stdout().lock(), "{text}")?;
    Ok(())
}

/// Color only for a person who reads stdout.
fn report_theme(stdout_is_terminal: bool, active: Theme) -> Theme {
    if stdout_is_terminal {
        active
    } else {
        Theme::dark(false)
    }
}

/// What a running server knows. Never starts one.
fn server_view(client: &ServerClient) -> ServerView {
    // The snapshot is what tells another protocol from an unreachable server.
    let process = match client.snapshot() {
        Ok((process, _)) => process,
        Err(error) => {
            return read_record(client.paths())
                .filter(|_| is_protocol_mismatch(&error))
                .map_or(ServerView::NotRunning, |found| {
                    ServerView::DifferentVersion { pid: found.pid }
                });
        }
    };
    // It answered, so it runs. Without the list, nobody's registration is known.
    let (tuis, omitted) = client
        .live_tuis(process.generation)
        .unwrap_or_else(|_| (Vec::new(), true));
    ServerView::Running {
        pid: process.pid,
        live: tuis
            .into_iter()
            .map(|tui| Registered {
                tui_id: tui.tui_id.to_string(),
                receiver_enabled: tui.receiver_enabled,
            })
            .collect(),
        omitted,
    }
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
