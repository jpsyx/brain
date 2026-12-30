//! `brain server status`. Reads the ownership record and asks a running server.

use std::io::Write as _;

use anyhow::Result;

use crate::ownership::report::{Registered, ServerView, render};
use crate::server::control::{ServerClient, is_protocol_mismatch};
use crate::server::lifecycle::{pid_alive, read_record};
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
        render(&report, Theme::active())
    };
    writeln!(std::io::stdout().lock(), "{text}")?;
    Ok(())
}

/// What a running server knows. Never starts one.
fn server_view(client: &ServerClient) -> ServerView {
    let Some(process) = read_record(client.paths()).filter(|found| pid_alive(found.pid)) else {
        return ServerView::NotRunning;
    };
    let pid = process.pid;
    // The snapshot is what tells another protocol from an unreachable server.
    match client
        .snapshot()
        .and_then(|_| client.live_tuis(process.generation))
    {
        Ok((tuis, omitted)) => ServerView::Running {
            pid,
            live: tuis
                .into_iter()
                .map(|tui| Registered {
                    tui_id: tui.tui_id.to_string(),
                    receiver_enabled: tui.receiver_enabled,
                    accepting: tui.accepting,
                })
                .collect(),
            omitted,
        },
        Err(error) if is_protocol_mismatch(&error) => ServerView::DifferentVersion { pid },
        Err(error) => {
            crate::logging::log(format!("server status: no answer: {error:#}"));
            ServerView::NotRunning
        }
    }
}
