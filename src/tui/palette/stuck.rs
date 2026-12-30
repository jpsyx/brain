//! The picker of **Clear a stuck session**.

use crossterm::event::KeyEvent;

use super::model::{CommandPalette, PaletteControls, PaletteRow, PaletteStep};
use crate::ownership::release::{Reason, StuckSession, Target};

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

/// What choosing the row does comes first and the workspace, whose name may have
/// any length, comes last: a narrow terminal cuts the end of a row. Without the
/// workspace, every row fits 80 columns.
fn label(session: &StuckSession) -> String {
    let state = match session.reason {
        Reason::AgentRunning => "still running, choosing it stops it",
        Reason::ProcessesRemain => "some processes may still be running",
        Reason::Unidentified => "a process that may be its agent runs",
        Reason::RestartNeeded => "needs a restart of this computer",
        Reason::Unknown => "may still be running",
    };
    let (frontend, id) = match &session.target {
        Target::Session(conversation) => (conversation.frontend, short_id(&conversation.native_id)),
        Target::Launch { frontend, nonce } => {
            let nonce = nonce.chars().take(8).collect::<String>();
            (*frontend, format!("launch:{nonce}"))
        }
    };
    let frontend = frontend.as_str();
    format!("{state} · {frontend} {id} · {}", session.workspace)
}

/// Both ends of a long ID. Codex and other time-ordered IDs that were made
/// close together start with the same characters.
fn short_id(id: &str) -> String {
    const START: usize = 8;
    const END: usize = 4;
    let length = id.chars().count();
    if length <= START + 1 + END {
        return id.to_owned();
    }
    let start = id.chars().take(START).collect::<String>();
    let end = id.chars().skip(length - END).collect::<String>();
    format!("{start}…{end}")
}
