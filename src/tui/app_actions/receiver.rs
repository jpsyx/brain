//! Persistent receiver intent and status actions shared by both TUI palettes.

use crate::tui::App;
use crate::tui::modal_state::FlashKind;

impl App {
    pub(crate) fn refresh_receiver_enabled(&mut self) {
        self.services.ownership_work().cancel_receiver_status();
        match crate::command::server::receiver_enabled(self.context.command()) {
            Ok(enabled) => self.receiver.record_intent(enabled),
            Err(error) => crate::logging::log(format!(
                "refreshing receiver palette state failed: {error:#}"
            )),
        }
    }

    pub(crate) fn toggle_receiver(&mut self) {
        match self.services.apply_receiver_action(
            self.context.command(),
            crate::workspace::ReceiverAction::Toggle,
        ) {
            Ok(outcome) => {
                self.receiver.record_intent(outcome.enabled());
                self.status.set_flash(outcome.refresh_warning().map_or_else(
                    || {
                        FlashKind::Info(format!(
                            "receiver {}",
                            if outcome.enabled() {
                                "enabled"
                            } else {
                                "disabled"
                            }
                        ))
                    },
                    |warning| {
                        FlashKind::Error(format!(
                            "receiver {}; warning: {warning}",
                            if outcome.enabled() {
                                "enabled"
                            } else {
                                "disabled"
                            }
                        ))
                    },
                ));
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver toggle failed error={}",
                    crate::logging::format_error_chain(error.as_ref())
                ));
                self.status.set_flash(FlashKind::Error(format!(
                    "receiver enablement failed: {error:#}"
                )));
            }
        }
    }

    pub(super) fn show_receiver_status(&mut self) {
        crate::logging::log("palette request receiver server status");
        self.services
            .ownership_work()
            .read_receiver_status(self.context.command().clone());
        self.status
            .set_flash(FlashKind::Info("Reading receiver status...".to_owned()));
    }

    pub(in crate::tui) fn show_receiver_status_result(
        &mut self,
        result: anyhow::Result<(bool, String)>,
    ) {
        match result {
            Ok((enabled, text)) => {
                self.receiver.record_intent(enabled);
                self.status.set_flash(FlashKind::Info(text));
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver status read failed error={}",
                    crate::logging::format_error_chain(error.as_ref())
                ));
                self.status.set_flash(FlashKind::Error(format!(
                    "receiver status failed: {error:#}"
                )));
            }
        }
    }
}
