//! Nonblocking TUI tick polling and shutdown cancellation for pending manual
//! and skill launch preparations and post-spawn readiness tracking.

use std::time::Instant;

use crate::agent::{LaunchFailureStage, ReadinessState, classify_stage_failure};
use crate::tui::App;
use crate::tui::state::{PendingLaunchOutcome, PendingLaunchTarget};

impl App {
    /// Poll any completed background launch preparations and readiness markers
    /// without blocking.
    pub(in crate::tui) fn poll_pending_launches(&mut self) {
        if self.brain.has_pending_launches() {
            for settled in self.brain.poll_pending_launches() {
                match settled.outcome {
                    Ok(PendingLaunchOutcome::Manual(manual)) => {
                        let is_main = matches!(settled.target, PendingLaunchTarget::Main);
                        if let Err(error) = self.finish_prepared_manual_launch(*manual) {
                            if is_main {
                                self.brain.record_interactive_session_launch_failed();
                                self.brain.clear_session();
                            }
                            self.report_manual_launch_error(&error);
                        }
                    }
                    Ok(PendingLaunchOutcome::Skill(skill)) => {
                        self.finish_prepared_skill_launch(*skill);
                    }
                    Ok(PendingLaunchOutcome::SkillFailed { spec, token, error }) => {
                        self.handle_failed_skill_launch(&spec, &token, error);
                    }
                    #[cfg(test)]
                    Ok(PendingLaunchOutcome::Unit) => {}
                    Err(error) => {
                        crate::logging::log(format!(
                            "pending launch failed target={:?} generation={} error={error}",
                            settled.target, settled.generation
                        ));
                        if matches!(settled.target, PendingLaunchTarget::Main) {
                            self.brain.record_interactive_session_launch_failed();
                            self.brain.clear_session();
                        }
                        self.report_manual_launch_error(&error.into());
                    }
                }
            }
        }
        for (target, state) in self.brain.poll_launch_readiness(Instant::now()) {
            match state {
                ReadinessState::Ready | ReadinessState::Pending => {}
                ReadinessState::TimedOut | ReadinessState::ExitedBeforeReady => {
                    let category = classify_stage_failure(LaunchFailureStage::ReadinessTimeout);
                    crate::logging::log(format!(
                        "launch readiness failed target={target:?} state={state:?} category={}",
                        category.code()
                    ));
                    let err = anyhow::anyhow!("{}", category.remedy());
                    self.report_manual_launch_error(&err);
                }
            }
        }
    }

    /// Cancel all in-flight launch preparations during orderly shutdown.
    pub(in crate::tui) fn cancel_pending_launches(&mut self) {
        self.brain.cancel_all_pending_launches();
    }

    #[cfg(test)]
    pub(crate) fn drain_pending_launches_for_test(&mut self) {
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while self.brain.has_pending_launches() && Instant::now() < deadline {
            self.poll_pending_launches();
            if self.brain.has_pending_launches() {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        self.poll_pending_launches();
    }
}
