//! The `tuis` table.

use rusqlite::params;

use crate::ownership::model::{TuiId, TuiRow};
use crate::ownership::schema::{Record, RecordError};

impl Record {
    /// Add this TUI. Adding it again changes nothing.
    pub fn insert_tui(&self, tui: &TuiRow) -> Result<(), RecordError> {
        self.write_checked(|conn| {
            super::read::contents(conn)?;
            conn.execute(
                "INSERT INTO tuis (tui_id, workspace_id, workspace_name, brain_version, pid,
                                   process_started, live_lock, started_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT DO NOTHING",
                params![
                    tui.tui_id.to_string(),
                    tui.workspace_id,
                    tui.workspace_name,
                    tui.brain_version,
                    tui.process.pid,
                    tui.process.started,
                    tui.live_lock,
                    tui.started_at,
                ],
            )?;
            Ok(())
        })
    }

    /// Remove a TUI that owns no launch.
    pub fn remove_idle_tui(&self, tui: TuiId) -> Result<bool, RecordError> {
        self.write_checked(|conn| {
            Ok(conn.execute(
                "DELETE FROM tuis WHERE tui_id = ?1
                 AND NOT EXISTS (SELECT 1 FROM launches WHERE launches.tui_id = tuis.tui_id)",
                [tui.to_string()],
            )? == 1)
        })
    }
}
