//! Nonblocking TUI tick polling and shutdown cancellation for pending manual
//! and skill launch preparations and post-spawn readiness tracking.

use std::time::Instant;

use crate::agent::{LaunchFailureStage, ReadinessState, classify_stage_failure};
use crate::tui::App;

impl App {
    /// Poll any completed background launch preparations and readiness markers
    /// without blocking.
    pub(in crate::tui) fn poll_pending_launches(&mut self) {
        if self.brain.has_pending_launches() {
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
}
