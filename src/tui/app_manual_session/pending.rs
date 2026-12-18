//! Nonblocking TUI tick polling and shutdown cancellation for pending manual
//! and skill launch preparations.

use crate::tui::App;

impl App {
    /// Poll any completed background launch preparations without blocking.
    pub(in crate::tui) fn poll_pending_launches(&mut self) {
        for settled in self.brain.poll_pending_launches() {
            if let Err(error) = settled.outcome {
                crate::logging::log(format!(
                    "pending launch failed target={:?} generation={} error={error}",
                    settled.target, settled.generation
                ));
                self.report_manual_launch_error(&error.into());
            }
        }
    }

    /// Cancel all in-flight launch preparations during orderly shutdown.
    pub(in crate::tui) fn cancel_pending_launches(&mut self) {
        self.brain.cancel_all_pending_launches();
    }
}
