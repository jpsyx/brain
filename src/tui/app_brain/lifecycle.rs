//! Main-panel shutdown, ticking, and reload lifecycle.

use crate::tui::App;
use crate::tui::modal_state::FlashKind;

use crate::tui::app_brain::launch::arrival::ExitedPanel;

impl App {
    #[cfg(test)]
    pub(in crate::tui) fn stop_main_controller(&mut self) -> bool {
        self.retire_main_session(
            crate::tui::app_manual_session::MainRetireReason::StartupFailed,
        )
    }

    /// Retire an exited Main controller according to its exit classification.
    /// A normal established exit closes Main into its process-owned reservation
    /// without auto-relaunching.
    pub(crate) fn close_exited_brain_panel(&mut self) -> bool {
        let Some(observation) = self
            .brain
            .main_controller()
            .map(crate::agent::AgentController::exit_observation)
        else {
            return false;
        };
        let Some(outcome) = self
            .brain
            .main_exit_decision(observation, self.services.monotonic_now())
        else {
            return false;
        };
        crate::logging::log(format!(
            "main brain panel exited outcome={}",
            match &outcome {
                ExitedPanel::Close => "close",
                ExitedPanel::StartupFailed => "startup_failed",
                ExitedPanel::RetryFresh { .. } => "retry_fresh",
            }
        ));
        match outcome {
            ExitedPanel::Close => {
                let _ = self.retire_main_session(
                    crate::tui::app_manual_session::MainRetireReason::NormalExit,
                );
                true
            }
            ExitedPanel::StartupFailed => {
                if self.retire_main_session(
                    crate::tui::app_manual_session::MainRetireReason::StartupFailed,
                ) {
                    self.report_main_startup_exit();
                }
                true
            }
            ExitedPanel::RetryFresh { refused } => {
                if !self.retire_main_session(
                    crate::tui::app_manual_session::MainRetireReason::RetryFresh,
                ) {
                    return true;
                }
                self.brain.refuse_resume_id(refused);
                if let Err(error) = self.launch_manual_session(
                    crate::tui::app_manual_session::ManualLaunchTarget::Main,
                    None,
                ) {
                    self.report_manual_launch_error(&error);
                } else {
                    self.status.set_alert(Some(
                        crate::tui::app_manual_session::history::MAIN_REOPEN_MISSING_HISTORY
                            .to_owned(),
                    ));
                }
                true
            }
        }
    }

    pub(in crate::tui) fn report_main_startup_exit(&mut self) {
        self.status.set_alert(Some(self.startup_exit_notice()));
    }

    pub(in crate::tui) fn startup_exit_notice(&self) -> String {
        format!(
            "{} unavailable: exited during startup",
            self.context.agent_kind().label()
        )
    }

    /// End every live agent child before the owning shell drops its transports.
    pub(crate) fn shutdown_agent_controllers(&mut self) -> Vec<crate::agent::AgentError> {
        let mut errors = self.cancel_pending_launches();
        for token in self.brain.live_skill_tokens() {
            crate::skill_session::signal::clear(self.context.workspace(), &token);
        }
        errors.extend(self.brain.shutdown_controllers());
        errors
    }

    /// Re-read the CSVs after a brain interaction; route any error to
    /// the flash line so a transient load failure doesn't block the
    /// focus switch the user actually asked for.
    pub(crate) fn reload_after_brain(&mut self) {
        if let Err(error) = self.reload_tasks() {
            crate::logging::log(format!(
                "reload after brain failed error={}",
                crate::logging::format_error_chain(error.as_ref())
            ));
            self.status
                .set_flash(FlashKind::Error(format!("⚠ reload failed: {error}")));
        }
    }

    /// User-triggered refresh (the `r` shortcut). Re-reads the CSVs and
    /// flashes a confirmation so the user sees that the repaint
    /// actually happened, even when nothing visible changed.
    pub(crate) fn refresh(&mut self) {
        crate::tui::runtime::tick::refresh(self);
    }
}
