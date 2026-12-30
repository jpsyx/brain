//! Nonblocking TUI tick polling and shutdown cancellation for pending manual
//! and skill launch preparations and post-spawn readiness tracking.

#[cfg(test)]
use std::time::Instant;

use crate::agent::{LaunchFailureStage, ReadinessState, classify_stage_failure};
use crate::tui::App;
use crate::tui::state::{
    AdmissionKind, FailedSessionTarget, PendingLaunchOutcome, PendingLaunchTarget,
};

impl App {
    /// Poll any completed background launch preparations and readiness markers
    /// without blocking.
    pub(in crate::tui) fn poll_pending_launches(&mut self) {
        self.brain.drain_retired_pending_workers();
        self.drain_retained_failed_controllers();
        if !self.services.ownership_recovered() {
            return;
        }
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
                    self.retire_fenced_skill_slot(&settled.outcome);
                    // Dropping `settled` disposes only its own PreparedLaunch bundle.
                    continue;
                }
                self.dispatch_authorized_pending_launch(settled);
            }
        }
        let now = self.services.monotonic_now();
        for (target, _generation, state) in self.brain.poll_launch_readiness(now) {
            match state {
                ReadinessState::Ready => {
                    if matches!(target, PendingLaunchTarget::Main) {
                        let _ = self.drain_main_requests();
                    }
                }
                ReadinessState::Pending => {}
                ReadinessState::TimedOut | ReadinessState::ExitedBeforeReady => {
                    let category = classify_stage_failure(LaunchFailureStage::ReadinessTimeout);
                    crate::logging::log(format!(
                        "launch readiness failed target={target:?} state={state:?} category={}",
                        category.code()
                    ));
                    if matches!(target, PendingLaunchTarget::Main) {
                        let discarded = self.brain.discard_main_requests();
                        if discarded > 0 {
                            crate::logging::log(format!(
                                "main readiness failure discarded unsent requests count={discarded}"
                            ));
                            self.status.set_flash(crate::tui::modal_state::FlashKind::Info(
                                format!(
                                    "Discarded {discarded} unsent request{}.",
                                    if discarded == 1 { "" } else { "s" }
                                ),
                            ));
                        }
                        if matches!(state, ReadinessState::ExitedBeforeReady)
                            && self.close_exited_brain_panel()
                        {
                            continue;
                        }
                    }
                    let err = anyhow::Error::from(crate::agent::AgentError::Frontend(
                        category.remedy().to_owned(),
                    ));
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
            self.retire_fenced_skill_slot(&settled.outcome);
            return;
        }
        match settled.outcome {
            Ok(PendingLaunchOutcome::Manual(manual)) => {
                let is_main = matches!(settled.target, PendingLaunchTarget::Main);
                let additional_was_saved = match &settled.target {
                    PendingLaunchTarget::Additional(id) => {
                        crate::manual_session::ManualSessionId::parse(id)
                            .is_some_and(|manual_id| self.is_saved_additional(&manual_id))
                    }
                    PendingLaunchTarget::Main | PendingLaunchTarget::Skill(_) => false,
                };
                match self.finish_prepared_manual_launch(*manual) {
                    Ok(_) => self.clear_failed_pending_launch(&settled.target),
                    Err(error) => {
                        if is_main {
                            let _ = self.brain.discard_main_requests();
                            self.brain.record_interactive_session_launch_failed();
                            self.brain.clear_session();
                        }
                        self.record_failed_pending_launch(&settled.target, additional_was_saved);
                        self.rollback_failed_launch_admission(&settled.target);
                        self.report_manual_launch_error(&error);
                    }
                }
            }
            Ok(PendingLaunchOutcome::Skill(skill)) => {
                self.finish_prepared_skill_launch(*skill);
            }
            Ok(PendingLaunchOutcome::SkillFailed { spec, token, error }) => {
                let _ = self.brain.take_pending_skill_token(spec.key);
                self.rollback_failed_launch_admission(&settled.target);
                self.handle_failed_skill_launch(&spec, &token, error);
            }
            #[cfg(test)]
            Ok(PendingLaunchOutcome::Unit) => {}
            Err(error) => {
                crate::logging::log(format!(
                    "pending launch failed target={:?} generation={} error={}",
                    settled.target, settled.generation, error.log_detail()
                ));
                if matches!(settled.target, PendingLaunchTarget::Main) {
                    let _ = self.brain.discard_main_requests();
                    self.brain.record_interactive_session_launch_failed();
                    self.brain.clear_session();
                } else if let PendingLaunchTarget::Skill(key) = settled.target
                    && let Some(token) = self.brain.take_pending_skill_token(key)
                {
                    crate::skill_session::signal::clear(self.context.workspace(), &token);
                }
                self.record_failed_pending_launch(&settled.target, true);
                self.rollback_failed_launch_admission(&settled.target);
                self.report_manual_launch_error(&error.into());
            }
        }
    }

    fn is_saved_additional(&self, manual_id: &crate::manual_session::ManualSessionId) -> bool {
        self.services
            .manual_sessions(&self.manual_session_scope())
            .is_ok_and(|records| records.iter().any(|record| record.id == *manual_id))
    }

    fn record_failed_pending_launch(
        &mut self,
        target: &PendingLaunchTarget,
        additional_was_saved: bool,
    ) {
        match target {
            PendingLaunchTarget::Main => {
                self.brain.failed_sessions_mut().record(
                    FailedSessionTarget::Main,
                    crate::manual_session::MAIN_SESSION_TITLE,
                    "Main could not start",
                );
            }
            PendingLaunchTarget::Additional(id) => {
                if !additional_was_saved {
                    return;
                }
                if let Some(manual_id) = crate::manual_session::ManualSessionId::parse(id)
                    && self.is_saved_additional(&manual_id)
                {
                    let title = self
                        .brain
                        .admissions()
                        .find_by_kind(&AdmissionKind::Manual(manual_id.clone()))
                        .map_or_else(|| "Session".to_owned(), |entry| entry.title.clone());
                    self.brain.failed_sessions_mut().record(
                        FailedSessionTarget::Additional(manual_id),
                        title,
                        "Session could not start",
                    );
                }
            }
            PendingLaunchTarget::Skill(key) => {
                let title = self
                    .brain
                    .admissions()
                    .find_by_kind(&AdmissionKind::Skill(*key))
                    .map_or_else(|| "Skill".to_owned(), |entry| entry.title.clone());
                self.brain.failed_sessions_mut().record(
                    FailedSessionTarget::Skill(*key),
                    title,
                    "Skill session could not start",
                );
            }
        }
    }

    fn clear_failed_pending_launch(&mut self, target: &PendingLaunchTarget) {
        match target {
            PendingLaunchTarget::Main => {
                self.brain
                    .failed_sessions_mut()
                    .clear_target(&FailedSessionTarget::Main);
            }
            PendingLaunchTarget::Additional(id) => {
                if let Some(manual_id) = crate::manual_session::ManualSessionId::parse(id) {
                    self.brain
                        .failed_sessions_mut()
                        .clear_target(&FailedSessionTarget::Additional(manual_id));
                }
            }
            PendingLaunchTarget::Skill(key) => {
                self.brain
                    .failed_sessions_mut()
                    .clear_target(&FailedSessionTarget::Skill(*key));
            }
        }
    }

    /// Retry shutdown for any unstopped post-spawn failed-shutdown controllers
    /// (D48 M2-F4), running deferred DB cleanup exactly once when shutdown succeeds.
    pub(in crate::tui) fn drain_retained_failed_controllers(
        &mut self,
    ) -> Vec<crate::agent::AgentError> {
        self.drain_retained_controllers(true)
    }

    fn drain_retained_controllers(&mut self, interactive: bool) -> Vec<crate::agent::AgentError> {
        let mut errors = Vec::new();
        if !self.brain.has_retained_cleanups() {
            return errors;
        }
        let retained = self.brain.take_retained_failed_controllers();
        let mut main_finalize_attempted = false;
        let mut additional_attempted = std::collections::BTreeSet::new();
        for mut item in retained {
            let ownership_nonce = item.controller.watched_launch().map(|launch| launch.nonce);
            let shutdown_err = if interactive {
                item.controller.shutdown_interactive().err()
            } else {
                item.controller.shutdown().err()
            };
            if shutdown_err.is_some() || item.controller.has_pending_cleanup() {
                if let Some(err) = shutdown_err {
                    crate::logging::log(format!(
                        "retained failed-launch controller shutdown still failing target={:?} error={err}",
                        item.target
                    ));
                    errors.push(err);
                } else if !interactive {
                    errors.push(crate::agent::AgentError::Transport(
                        "retained controller still has pending cleanup".to_owned(),
                    ));
                }
                self.brain.retain_failed_controller(item);
                continue;
            }
            if item.manual_cleanup.is_none() {
                match &item.target {
                    PendingLaunchTarget::Main => {
                        main_finalize_attempted = true;
                        let old_handles = self.brain.projected_handles();
                        let reason = self.brain.take_deferred_main_retire().unwrap_or(
                            super::MainRetirement {
                                reason: super::retire::MainRetireReason::StartupFailed,
                                ownership_nonce,
                            },
                        );
                        if !self.finalize_main_retirement(reason, &old_handles) {
                            errors.push(crate::agent::AgentError::Frontend(
                                "deferred main session retirement still pending after store error"
                                    .to_owned(),
                            ));
                        }
                        continue;
                    }
                    PendingLaunchTarget::Additional(manual_id_str) => {
                        if let Some(deferred) =
                            self.brain.take_deferred_additional_retire(manual_id_str)
                        {
                            additional_attempted.insert(manual_id_str.clone());
                            if let Err(error) = self.finalize_additional_retirement(
                                deferred.tab_id,
                                &deferred.manual_id,
                                deferred.kind,
                            ) {
                                errors.push(crate::agent::AgentError::Frontend(format!(
                                    "deferred additional session cleanup still pending after store error: {error:#}"
                                )));
                            }
                        }
                        continue;
                    }
                    PendingLaunchTarget::Skill(_) => continue,
                }
            }
            if let Some(ref cleanup) = item.manual_cleanup {
                let result = match cleanup.kind {
                    crate::tui::state::ManualCleanupKind::ReservedReuse => Ok(()),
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
                        errors.push(crate::agent::AgentError::Frontend(format!(
                            "deferred manual session cleanup failed: {error:#}"
                        )));
                        self.brain.retain_failed_controller(item);
                    }
                }
            }
        }
        if !main_finalize_attempted
            && !self.brain.has_retained_failed(&PendingLaunchTarget::Main)
            && let Some(reason) = self.brain.take_deferred_main_retire()
        {
            let old_handles = self.brain.projected_handles();
            if !self.finalize_main_retirement(reason, &old_handles) {
                errors.push(crate::agent::AgentError::Frontend(
                    "deferred main session retirement still pending after store error".to_owned(),
                ));
            }
        }
        for key in self.brain.deferred_additional_retire_keys() {
            if additional_attempted.contains(&key)
                || self
                    .brain
                    .has_retained_failed(&PendingLaunchTarget::Additional(key.clone()))
            {
                continue;
            }
            if let Some(deferred) = self.brain.take_deferred_additional_retire(&key)
                && let Err(error) = self.finalize_additional_retirement(
                    deferred.tab_id,
                    &deferred.manual_id,
                    deferred.kind,
                )
            {
                errors.push(crate::agent::AgentError::Frontend(format!(
                    "deferred additional session cleanup still pending after store error: {error:#}"
                )));
            }
        }
        errors
    }

    fn retire_fenced_skill_slot(
        &self,
        outcome: &Result<PendingLaunchOutcome, crate::agent::AgentError>,
    ) {
        let token = match outcome {
            Ok(PendingLaunchOutcome::Skill(skill)) => Some(skill.token.as_str()),
            Ok(PendingLaunchOutcome::SkillFailed { token, .. }) => Some(token.as_str()),
            _ => None,
        };
        if let Some(token) = token {
            crate::skill_session::signal::clear(self.context.workspace(), token);
        }
    }

    /// Cancel all in-flight launch preparations during orderly shutdown.
    pub(in crate::tui) fn cancel_pending_launches(&mut self) -> Vec<crate::agent::AgentError> {
        self.brain.cancel_all_pending_launches();
        for token in self.brain.drain_pending_skill_tokens() {
            crate::skill_session::signal::clear(self.context.workspace(), &token);
        }
        self.drain_retained_controllers(false)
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
