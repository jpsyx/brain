//! A running TUI in the ownership record, for tests that register with a server.

use std::path::Path;

use brain::ownership::handle::{Home, Ownership};
use brain::ownership::model::{AgentProcess, TuiId, TuiRow};
use brain::startup_migration::live::{self, LiveGuard};
use brain::workspace::WorkspaceId;

/// The TUI ends when this is dropped.
pub struct OwnedTui {
    pub id: TuiId,
    #[allow(dead_code)] // Only some suites claim conversations.
    pub ownership: Ownership,
    _live: LiveGuard,
}

pub fn own_tui(home: &Path, workspace_id: WorkspaceId, name: &str) -> OwnedTui {
    let live = LiveGuard::register_tui(home, workspace_id, name).expect("live record");
    let row = TuiRow {
        tui_id: TuiId::new(),
        workspace_id: workspace_id.to_string(),
        workspace_name: name.to_owned(),
        brain_version: env!("CARGO_PKG_VERSION").to_owned(),
        process: AgentProcess {
            pid: std::process::id(),
            started: None,
        },
        live_lock: live.lock_name().to_owned(),
        started_at: 1,
        superseded: false,
    };
    let computer = Home::new(home.to_path_buf(), live::lock_held).expect("boot ID");
    let ownership = Ownership::register(computer, row).expect("ownership record");
    OwnedTui {
        id: ownership.tui_id(),
        ownership,
        _live: live,
    }
}
