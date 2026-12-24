use super::*;

use crate::tui::app_manual_session::{MainHistoryState, MainRetireReason, ManualSetIntent};
use crate::tui::modal_state::FlashKind;
use crate::tui::runtime::TuiRuntime;
use crate::tui::state::{AdmissionPhase, PendingLaunchTarget};

mod additional;
mod main_shutdown;
mod main_store_errors;

fn bundle_root_for(app: &App, tab: BrainTab) -> PathBuf {
    app.brain
        .active_controller(tab)
        .expect("live controller")
        .active_lifecycle_dir()
        .expect("launch bundle lifecycle dir")
        .parent()
        .expect("bundle root")
        .to_path_buf()
}

fn lock_pid_for_instance(state_db_path: &Path, instance: &str) -> Option<i64> {
    let conn = rusqlite::Connection::open(state_db_path).expect("open state db");
    conn.query_row(
        "SELECT locked_pid FROM brain_sessions WHERE brain_instance_id = ?1 AND locked_pid IS NOT NULL",
        [instance],
        |row| row.get(0),
    )
    .ok()
}

fn open_claude_app(temporary: &tempfile::TempDir) -> (App, SessionScope, PathBuf) {
    let cli = Cli::parse_from(["tasks"]);
    let app = test_app(temporary, &cli, AgentKind::Claude);
    let scope = interactive_scope(&app);
    let state_db = app.context.state_db_path().to_path_buf();
    (app, scope, state_db)
}
