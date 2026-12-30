use crate::tui::App;
use crate::tui::app_manual_session::ManualLaunchTarget;
use crate::tui::modal_state::FlashKind;
use crate::tui::model::BrainTab;
use crate::tui::state::{
    AdmissionPhase, DELIVERY_UNCERTAIN, PendingLaunchTarget, Submission, use_initial_prompt,
};

impl App {
    /// Select Main and optionally submit a prompt through one single boundary,
    /// launching Main when closed or queuing onto an already-pending Main
    /// generation.
    pub(crate) fn open_or_focus_brain(&mut self, prompt: Option<&str>) -> bool {
        let payload = prompt.map(str::trim).filter(|text| !text.is_empty());
        if self.brain.is_main_closing() {
            self.status.set_flash(FlashKind::Info(
                crate::tui::app_manual_session::history::MAIN_STILL_CLOSING.to_owned(),
            ));
            return false;
        }
        if self
            .brain
            .main_controller()
            .is_some_and(|controller| controller.is_alive().unwrap_or(false))
        {
            self.select_brain_tab(BrainTab::Main);
            if let Some(text) = payload {
                let Some(handle) = self.brain.admissions().handle_for_tab(BrainTab::Main) else {
                    return false;
                };
                if let Err(reason) = self.brain.enqueue_main_request(handle.generation, text) {
                    crate::logging::log(format!("main request rejected: {reason}"));
                    return false;
                }
                return self.drain_main_requests();
            }
            return true;
        }

        // If Main is already preparing (`Starting`), coalesce focus onto Main
        // and queue any non-blank follow-up payload for that exact generation.
        match self
            .brain
            .preflight_pending_launch(&PendingLaunchTarget::Main)
        {
            Ok(Some(existing_generation)) => {
                let _ = self.select_brain_tab(BrainTab::Main);
                if let Some(text) = payload
                    && let Err(reason) = self.brain.enqueue_main_request(existing_generation, text)
                {
                    crate::logging::log(format!("pending main request rejected: {reason}"));
                    return false;
                }
                return true;
            }
            Ok(None) => {}
            Err(error) => {
                if self.brain.active_phase(BrainTab::Main) == Some(AdmissionPhase::Stopped) {
                    self.fail_stopped_reopen(&PendingLaunchTarget::Main);
                }
                self.report_manual_launch_error(&error.into());
                return false;
            }
        }

        let initial_prompt = use_initial_prompt(true, payload).then(|| payload.unwrap_or_default());
        if self.brain.main_controller().is_some() {
            return self.reopen_exited_main(initial_prompt);
        }
        self.start_requested_main(initial_prompt, true)
    }

    pub(in crate::tui) fn start_requested_main(
        &mut self,
        initial_prompt: Option<&str>,
        select_on_ready: bool,
    ) -> bool {
        let reopening_stopped =
            self.brain.active_phase(BrainTab::Main) == Some(AdmissionPhase::Stopped);
        self.brain.admissions_mut().mark_starting(BrainTab::Main);
        self.brain.begin_interactive_session_launch();
        match self.schedule_manual_launch(ManualLaunchTarget::Main, initial_prompt, select_on_ready)
        {
            Ok(()) => {
                #[cfg(test)]
                if self.brain.deterministic_pending_drain() {
                    return self.brain.main_controller().is_some();
                }
                true
            }
            Err(error) => {
                if reopening_stopped {
                    self.fail_stopped_reopen(&PendingLaunchTarget::Main);
                }
                let discarded = self.brain.discard_main_requests();
                if discarded > 0 {
                    crate::logging::log(format!(
                        "main launch failure discarded unsent requests count={discarded}"
                    ));
                }
                self.brain.record_interactive_session_launch_failed();
                self.brain.clear_session();
                self.report_manual_launch_error(&error);
                false
            }
        }
    }

    /// Drain queued Main requests in FIFO order for the currently live Main
    /// generation. Each payload is removed from the sendable queue **before**
    /// crossing `queue_after_active_turn` so errors can never replay it.
    pub(crate) fn drain_main_requests(&mut self) -> bool {
        let Some(entry) = self.brain.admissions().find_by_tab(BrainTab::Main) else {
            return true;
        };
        if entry.phase != AdmissionPhase::Live {
            return true;
        }
        let generation = entry.handle.generation;
        if self.brain.is_main_readiness_failed(generation) {
            let discarded = self.brain.discard_main_requests();
            if discarded > 0 {
                crate::logging::log(format!(
                    "main request drain refused after readiness failure discarded={discarded}"
                ));
            }
            return false;
        }
        if self.brain.should_wait_for_main_readiness() {
            return true;
        }
        if !self
            .brain
            .main_controller()
            .is_some_and(|controller| controller.is_alive().unwrap_or(false))
        {
            return false;
        }
        let mut all_ok = true;
        while !self.brain.should_wait_for_main_readiness() {
            let Some(request) = self.brain.pop_next_main_request(generation) else {
                break;
            };
            let seq = request.sequence_id;
            let payload = request.into_payload();
            let result = self
                .brain
                .main_controller_mut()
                .ok_or_else(|| {
                    crate::agent::AgentError::Transport("main controller absent".to_owned())
                })
                .and_then(|controller| controller.queue_after_active_turn(&payload));
            // Mark submission attempted before handling outcome so a post-send
            // exit can never auto-retry fresh without positive no-submission proof.
            self.brain.mark_resume_submission_sent();
            match result {
                Ok(()) => {
                    self.brain
                        .record_main_request_disposition(seq, Submission::HandedOff);
                    self.mark_brain_turn_started();
                }
                Err(error) => {
                    crate::logging::log(format!(
                        "main request delivery uncertain seq={seq} error={error}"
                    ));
                    self.brain
                        .record_main_request_disposition(seq, Submission::Uncertain);
                    let discarded = self.brain.discard_main_requests();
                    if discarded > 0 {
                        crate::logging::log(format!(
                            "main request uncertainty discarded remaining count={discarded}"
                        ));
                    }
                    self.status.set_error(DELIVERY_UNCERTAIN.to_owned());
                    all_ok = false;
                    break;
                }
            }
        }
        all_ok
    }
}
