//! The picker of **Clear a stuck session**.

use crossterm::event::KeyEvent;

use super::model::{CommandPalette, PaletteControls, PaletteRow, PaletteStep};
use crate::ownership::release::{Reason, StuckSession};

pub(crate) struct StuckSessionPicker {
    sessions: Vec<StuckSession>,
    palette: CommandPalette<usize>,
}

impl StuckSessionPicker {
    pub(crate) fn new(sessions: Vec<StuckSession>) -> Self {
        let rows = sessions
            .iter()
            .enumerate()
            .map(|(index, session)| PaletteRow::new(label(session), index, None))
            .collect();
        Self {
            sessions,
            palette: CommandPalette::new(
                "Clear a stuck session",
                None,
                rows,
                PaletteControls::COMMANDS,
            ),
        }
    }

    pub(crate) fn title(&self) -> &str {
        self.palette.title()
    }

    pub(crate) fn query(&self) -> &str {
        self.palette.query()
    }

    pub(crate) fn selected(&self) -> usize {
        self.palette.selected()
    }

    pub(crate) fn numbered_entries(&self) -> Vec<(String, Option<&'static str>)> {
        self.palette.numbered_entries()
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> PaletteStep<StuckSession> {
        match self.palette.handle_key(key) {
            PaletteStep::Continue => PaletteStep::Continue,
            PaletteStep::Cancel => PaletteStep::Cancel,
            PaletteStep::Confirm(index) => self
                .sessions
                .get(index)
                .map_or(PaletteStep::Continue, |session| {
                    PaletteStep::Confirm(session.clone())
                }),
        }
    }
}

/// Short enough for 80 columns: the full session ID is in `brain server status`.
fn label(session: &StuckSession) -> String {
    let (frontend, id) = session.address.split_once(' ').unwrap_or(("", ""));
    let id: String = if id.starts_with("launch:") {
        "not known yet".to_owned()
    } else {
        id.chars().take(8).collect()
    };
    let state = match session.reason {
        Reason::AgentRunning => "still running, choosing it stops it",
        Reason::ProcessesRemain => "some processes may still be running",
        Reason::Unidentified => "a process that may be its agent is running",
        Reason::RestartNeeded => "needs a restart of this computer",
        Reason::Unknown => "may still be running",
    };
    format!("{} · {frontend} {id} · {state}", session.workspace)
}
