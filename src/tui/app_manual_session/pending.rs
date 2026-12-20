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
        self.brain.drain_retired_pending_workers();
        self.drain_retained_failed_controllers();
        if self.brain.has_pending_launches() {
            for settled in self.brain.poll_pending_launches() {
                if !self
                    .brain
                    .is_pending_generation_authorized(&settled.target, settled.generation)
                {
                    crate::logging::log(format!(
                        "pending launch fenced stale target={:?} generation={}",
                        settled.target, settled.generation
                    ));
                    // Dropping `settled` disposes only its own PreparedLaunch bundle.
                    continue;
                }
                self.dispatch_authorized_pending_launch(settled);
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

    pub(in crate::tui) fn dispatch_authorized_pending_launch(
        &mut self,
        settled: crate::tui::state::SettledPendingLaunch,
    ) {
        if !self
            .brain
            .is_pending_generation_authorized(&settled.target, settled.generation)
        {
            crate::logging::log(format!(
                "pending launch dispatch fenced stale target={:?} generation={}",
                settled.target, settled.generation
            ));
            return;
        }
        match settled.outcome {
            Ok(PendingLaunchOutcome::Manual(manual)) => {
                let is_main = matches!(settled.target, PendingLaunchTarget::Main);
                if let Err(error) = self.finish_prepared_manual_launch(*manual) {
                    if is_main {
                        let _ = self.brain.discard_main_requests();
                        self.brain.record_interactive_session_launch_failed();
                        self.brain.clear_session();
                    }
                    self.rollback_failed_launch_admission(&settled.target);
                    self.report_manual_launch_error(&error);
                }
            }
            Ok(PendingLaunchOutcome::Skill(skill)) => {
                self.finish_prepared_skill_launch(*skill);
            }
            Ok(PendingLaunchOutcome::SkillFailed { spec, token, error }) => {
                self.rollback_failed_launch_admission(&settled.target);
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
                    let _ = self.brain.discard_main_requests();
                    self.brain.record_interactive_session_launch_failed();
                    self.brain.clear_session();
                }
                self.rollback_failed_launch_admission(&settled.target);
                self.report_manual_launch_error(&error.into());
            }
        }
    }

    /// Retry shutdown for any unstopped post-spawn failed-shutdown controllers
    /// (D48 M2-F4), running deferred DB cleanup exactly once when shutdown succeeds.
    pub(in crate::tui) fn drain_retained_failed_controllers(&mut self) {
        if !self.brain.has_retained_cleanups() {
            return;
        }
        let retained = self.brain.take_retained_failed_controllers();
        for mut item in retained {
            if let Err(error) = item.controller.shutdown() {
                crate::logging::log(format!(
                    "retained failed-launch controller shutdown still failing target={:?} error={error}",
                    item.target
                ));
                self.brain.retain_failed_controller(item);
                continue;
            }
            if item.manual_cleanup.is_none()
                && matches!(item.target, PendingLaunchTarget::Main)
            {
                let old_handles = self.brain.projected_handles();
                if let Some(handle) = self
                    .brain
                    .admissions()
                    .handle_for_tab(crate::tui::model::BrainTab::Main)
                {
                    self.brain.admissions_mut().remove(handle);
                }
                self.brain.clear_session();
                self.brain.disarm_resume_arrival();
                self.reconcile_brain_after_change(&old_handles);
                continue;
            }
            if let Some(ref cleanup) = item.manual_cleanup {
                let result = match cleanup.kind {
                    crate::tui::state::ManualCleanupKind::SavedClaimedOrReplaced => self
                        .services
                        .release_manual_session(&cleanup.record.id, &cleanup.scope),
                    crate::tui::state::ManualCleanupKind::AttachedResumed => self
                        .services
                        .detach_attached_manual_session(
                            &cleanup.record,
                            cleanup.pid,
                            &cleanup.scope,
                        ),
                    crate::tui::state::ManualCleanupKind::FreshMain => self
                        .services
                        .rollback_fresh_main_session(
                            &cleanup.record,
                            cleanup.pid,
                            &cleanup.scope,
                        ),
                    crate::tui::state::ManualCleanupKind::FreshAdditional => self
                        .services
                        .rollback_fresh_manual_session(
                            &cleanup.record,
                            cleanup.pid,
                            &cleanup.scope,
                        ),
                };
                if let Err(error) = result {
                    let terminal = error
                        .downcast_ref::<crate::state::ManualSessionStoreError>()
                        .is_some_and(|e| {
                            matches!(
                                e,
                                crate::state::ManualSessionStoreError::MappingNotFound
                                    | crate::state::ManualSessionStoreError::NativeSessionNotClaimed
                            )
                        });
                    if terminal {
                        crate::logging::log(format!(
                            "deferred manual session cleanup already settled or ownership changed: {error:#}"
                        ));
                    } else {
                        crate::logging::log(format!(
                            "deferred manual session cleanup failed after shutdown (retaining for retry): {error:#}"
                        ));
                        self.brain.retain_failed_controller(item);
                    }
                }
            }
        }
    }

    /// Cancel all in-flight launch preparations during orderly shutdown.
    pub(in crate::tui) fn cancel_pending_launches(&mut self) {
        self.brain.cancel_all_pending_launches();
        self.drain_retained_failed_controllers();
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
