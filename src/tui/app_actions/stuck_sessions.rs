//! **Clear a stuck session**: what the person sees at each step.

use crate::ownership::release::{Released, StuckSession};
use crate::tui::App;
use crate::tui::app_ownership::ClearStep;
use crate::tui::modal_state::FlashKind;
use crate::tui::overlay::{Overlay, open_overlay};
use crate::tui::palette::StuckSessionPicker;

impl App {
    pub(super) fn find_stuck_sessions(&mut self) {
        self.services.ownership_work().clearing().key_pressed = false;
        self.list_stuck_sessions();
    }

    fn list_stuck_sessions(&mut self) {
        self.services.ownership_work().find_stuck();
        self.inform("Looking for stuck sessions...");
    }

    pub(crate) fn clear_stuck_session(&mut self, session: StuckSession) {
        self.services.ownership_work().clearing().key_pressed = false;
        self.services
            .ownership_work()
            .clear_stuck(&self.context.command().workspace, session);
        self.inform("Clearing the session...");
    }

    pub(in crate::tui) fn show_clear_step(&mut self, step: ClearStep) {
        match step {
            ClearStep::Found(sessions) if sessions.is_empty() => {
                self.remove_stuck_session_banner();
                self.inform("No stuck sessions.");
            }
            ClearStep::Found(sessions) => {
                // Its first row is selected, so an Enter that was typed for
                // something else would choose it.
                let picker = Overlay::StuckSessionPicker(StuckSessionPicker::new(sessions));
                if self.services.ownership_work().clearing().key_pressed
                    || !open_overlay(&mut self.overlay, picker)
                {
                    self.inform("Stuck sessions found. Run Clear a stuck session again.");
                }
            }
            // Its agent runs, and its row did not say so: show the row that does.
            ClearStep::Done(Released::Declined) => self.list_stuck_sessions(),
            ClearStep::Done(released) if released.exit_code() == 0 => {
                self.remove_stuck_session_banner();
                self.inform(&released.message());
            }
            // The log gets no tab title.
            ClearStep::Done(released) => {
                let diagnostic = "a stuck session could not be cleared";
                self.set_stuck_session_banner(released.message(), diagnostic);
            }
            ClearStep::Failed(text) => self.set_stuck_session_banner(text.clone(), &text),
        }
    }

    /// The banner wraps, and the end of these texts says what to do.
    fn set_stuck_session_banner(&mut self, text: String, diagnostic: &str) {
        self.services.ownership_work().clearing().banner = Some(text.clone());
        self.status.set_error_with_diagnostic(text, diagnostic);
    }

    /// A success ends what this command's last banner said, and no other one.
    fn remove_stuck_session_banner(&mut self) {
        let banner = self.services.ownership_work().clearing().banner.take();
        if banner.is_some() && self.status.error() == banner.as_deref() {
            self.status.dismiss_error();
        }
    }

    fn inform(&mut self, text: &str) {
        self.status.set_flash(FlashKind::Info(text.to_owned()));
    }
}
