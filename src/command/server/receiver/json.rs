//! The `--json` form of `brain receiver` and `brain receiver status`.
//!
//! No address, URL or credential: those have their own commands.

use serde::Serialize;

use super::details::WorkspaceReport;
use super::enablement::{OwnerRow, ReceiverStatus};
use crate::ownership::report::Activity;

#[derive(Serialize)]
struct Document {
    schema_version: u32,
    workspaces: Vec<Entry>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
enum State {
    Ready,
    /// The server did not answer, or the ownership record could not be read.
    LiveStateUnavailable,
    NeedsSetup,
}

#[derive(Serialize)]
struct Entry {
    workspace: String,
    workspace_id: Option<String>,
    state: State,
    enabled: Option<bool>,
    tui_live: Option<bool>,
    server_running: Option<bool>,
    accepting: Option<bool>,
    owner: Option<String>,
    activity: Option<Activity>,
}

pub(super) fn render(reports: &[WorkspaceReport]) -> anyhow::Result<String> {
    let workspaces = reports.iter().map(workspace).collect();
    Ok(serde_json::to_string_pretty(&Document {
        schema_version: 1,
        workspaces,
    })?)
}

fn workspace(report: &WorkspaceReport) -> Entry {
    match report {
        WorkspaceReport::Details(details) => one(
            &details.workspace,
            &details.workspace_id,
            details.enabled,
            details.live,
        ),
        WorkspaceReport::Unavailable { workspace, .. } => Entry {
            workspace: workspace.clone(),
            workspace_id: None,
            state: State::NeedsSetup,
            enabled: None,
            tui_live: None,
            server_running: None,
            accepting: None,
            owner: None,
            activity: None,
        },
    }
}

fn one(name: &str, id: &str, enabled: bool, live: Option<ReceiverStatus>) -> Entry {
    let owner = match live.map(|status| status.owner) {
        Some(OwnerRow::Tui(owner)) => Some(owner),
        _ => None,
    };
    Entry {
        workspace: name.to_owned(),
        workspace_id: Some(id.to_owned()),
        state: match live {
            Some(status) if status.owner != OwnerRow::Unknown => State::Ready,
            _ => State::LiveStateUnavailable,
        },
        enabled: Some(enabled),
        tui_live: live.map(|status| status.tui_live),
        server_running: live.map(|status| status.server_running),
        accepting: live.map(|status| status.accepting),
        owner: owner.map(|owner| owner.tui_id.to_string()),
        activity: owner.map(|owner| owner.activity),
    }
}
