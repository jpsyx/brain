//! **Clear a stuck session**: what the person sees at each step.

use crate::ownership::release::{Released, StuckSession};
use crate::tui::App;
use crate::tui::app_ownership::ClearStep;
use crate::tui::modal_state::FlashKind;
use crate::tui::overlay::{Overlay, open_overlay};
use crate::tui::palette::StuckSessionPicker;

impl App {
    pub(super) fn find_stuck_sessions(&mut self) {
        self.services.ownership_work().find_stuck();
        self.inform("Looking for stuck sessions...");
    }

    pub(crate) fn clear_stuck_session(&mut self, session: StuckSession) {
        self.services.ownership_work().clear_stuck(session);
        self.inform("Clearing the session...");
    }

    pub(in crate::tui) fn show_clear_step(&mut self, step: ClearStep) {
        match step {
            ClearStep::Found(sessions) if sessions.is_empty() => self.inform("No stuck sessions."),
            ClearStep::Found(sessions) => {
                let picker = Overlay::StuckSessionPicker(StuckSessionPicker::new(sessions));
                if !open_overlay(&mut self.overlay, picker) {
                    self.inform("Close this window, then run Clear a stuck session again.");
                }
            }
            // Its agent runs, and its row did not say so: show the row that does.
            ClearStep::Done(Released::Declined) => self.find_stuck_sessions(),
            ClearStep::Done(released) if released.exit_code() == 0 => {
                self.inform(&released.message());
            }
            // The banner wraps, and the end of these texts says what to do. The
            // log gets no tab title.
            ClearStep::Done(released) => self.status.set_error_with_diagnostic(
                released.message(),
                "a stuck session could not be cleared",
            ),
            ClearStep::Failed(text) => self.status.set_error(text),
        }
    }

    fn inform(&mut self, text: &str) {
        self.status.set_flash(FlashKind::Info(text.to_owned()));
    }
}
