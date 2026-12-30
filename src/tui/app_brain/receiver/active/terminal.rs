//! Exact terminal authorization, effects, and local cleanup.

use crate::agent::{AgentObservationPhase, AgentSession, CompletionStatus, SessionStore};
use crate::tui::App;
use crate::tui::receiver::{ActiveReceiverRun, CleanupPendingReceiverRun};

use super::super::artifact::{CompletionExpectation, ReceiverCompletion, read_exact_completion};

impl App {
    pub(super) fn exact_receiver_completion(
        &self,
        active: &ActiveReceiverRun,
        path: &std::path::Path,
    ) -> Option<ReceiverCompletion> {
        let attribution = &active.attribution;
        let key = active.claim.job().id().to_string();
        let Some(locked) = self
            .services
            .locked_session_for_instance(attribution.instance(), attribution.scope())
        else {
            super::super::diag::note_edge(&key, "terminal", "no-locked-session");
            return None;
        };
        let Ok(actual_session) = AgentSession::new(locked) else {
            super::super::diag::note_edge(&key, "terminal", "invalid-session");
            return None;
        };
        if SessionStore::completion_status(&self.services, &actual_session, attribution.scope())
            != Some(CompletionStatus::Completed)
        {
            super::super::diag::note_edge(&key, "terminal", "not-completed");
            return None;
        }
        super::super::diag::clear(&key);
        let workspace_id = attribution.scope().workspace_id().to_string();
        let job_token = active.claim.job().token().to_string();
        read_exact_completion(
            path,
            &CompletionExpectation {
                job_token: &job_token,
                session_id: actual_session.as_str(),
                response_id: attribution.instance(),
                frontend: attribution.scope().agent_kind().as_str(),
                workspace_id: &workspace_id,
                actor_id: attribution.scope().actor().user_id().as_str(),
                channel: attribution.scope().actor().channel().as_str(),
            },
        )
    }

    pub(super) fn finish_completed_receiver_run(
        &mut self,
        active: ActiveReceiverRun,
        completed_session: &AgentSession,
        message: &str,
        observation: Option<&crate::state::ReceiverObservationSet>,
        observed_at_unix_ms: u64,
        authorized_at_unix_ms: u64,
    ) {
        let request = crate::state::ReceiverCompletionRequest {
            job_id: active.claim.job().id(),
            token: active.claim.job().token(),
            owner: active.claim.claim().owner(),
            registration: &active.attribution,
            completed_session,
            answer: message,
            observed_at_unix_ms,
            authorized_at_unix_ms,
        };
        let completed = self
            .services
            .complete_receiver_job_with_observation(&request, observation);
        match completed {
            Ok(Some(_)) => {}
            Ok(None) => {
                self.log_receiver_observation(&active, None, "artifact-not-committed");
                self.receiver
                    .store_durable_run(crate::tui::receiver::DurableReceiverRun::Active(active));
                return;
            }
            Err(_) => {
                self.log_receiver_observation(&active, None, "artifact-store");
                self.receiver
                    .store_durable_run(crate::tui::receiver::DurableReceiverRun::Active(active));
                return;
            }
        }
        #[cfg(test)]
        self.receiver.run_after_completion_commit_hook();
        crate::logging::log(format!(
            "receiver run completed channel={:?}",
            active.claim.job().inbound().channel
        ));
        self.begin_receiver_answer_cleanup(active);
    }

    pub(super) fn clean_exited_receiver_run_locally(&mut self, active: ActiveReceiverRun) {
        if active.claim.job().attempt_kind() == crate::state::ReceiverAttemptKind::Recovery {
            let now = self.receiver_now_unix_ms();
            let pid = i32::try_from(std::process::id()).unwrap_or(0);
            match self.services.establish_receiver_spawned_recovery_cleanup(
                active.claim.job().id(),
                active.claim.job().token(),
                active.claim.claim().owner(),
                &active.attribution,
                pid,
                now,
            ) {
                Ok(crate::state::ReceiverRecoveryCleanupOutcome::Exact(effect)) => {
                    self.continue_receiver_cleanup(CleanupPendingReceiverRun {
                        active: ActiveReceiverRun {
                            claim: active.claim.clone(),
                            attribution: active.attribution.clone(),
                            tab_id: active.tab_id,
                            _attachments: crate::tui::receiver::attachments::PreparedReceiverAttachments::empty(),
                        },
                        effect,
                        shutdown_complete: false,
                        artifacts_removed: false,
                        defer_once: false,
                    });
                    return;
                }
                Ok(crate::state::ReceiverRecoveryCleanupOutcome::Changed) => {
                    self.preserve_recovery_active(&active);
                    return;
                }
                Err(_) => {
                    crate::logging::log(format!(
                        "receiver recovery failed job={} boundary=process-exit-store",
                        active.claim.job().id()
                    ));
                    self.preserve_recovery_active(&active);
                    return;
                }
            }
        }
        if self.brain.try_shutdown_receiver_run(
            active.tab_id,
            active.claim.job().id(),
            active.attribution.instance(),
        ) != Ok(true)
        {
            super::super::diag::note("terminal", "shutdown-pending");
            self.receiver
                .store_durable_run(crate::tui::receiver::DurableReceiverRun::Active(active));
            return;
        }
        self.cleanup_receiver_instance_files(active.attribution.instance());
        self.receiver
            .store_durable_run(crate::tui::receiver::DurableReceiverRun::Exited(active));
        crate::logging::log("receiver exited after launch; retaining exact cleanup authority");
    }

    pub(in crate::tui::app_brain::receiver) fn hold_exited_receiver_run(
        &mut self,
        active: ActiveReceiverRun,
    ) {
        if matches!(
            self.services.receiver_run_retains_cleanup_authority(
                active.claim.job().id(),
                active.claim.job().token(),
                active.attribution.instance(),
            ),
            Ok(false)
        ) {
            super::super::diag::note("terminal", "cleanup-authority-gone");
            let old_handles = self.brain.projected_handles();
            let _ = self.brain.remove_shutdown_receiver_run(
                active.tab_id,
                active.claim.job().id(),
                active.attribution.instance(),
            );
            self.reconcile_brain_after_change(&old_handles);
            return;
        }
        self.receiver
            .store_durable_run(crate::tui::receiver::DurableReceiverRun::Exited(active));
    }

    fn preserve_recovery_active(&mut self, active: &ActiveReceiverRun) {
        self.receiver
            .store_durable_run(crate::tui::receiver::DurableReceiverRun::Active(
                crate::tui::receiver::ActiveReceiverRun {
                    claim: active.claim.clone(),
                    attribution: active.attribution.clone(),
                    tab_id: active.tab_id,
                    _attachments:
                        crate::tui::receiver::attachments::PreparedReceiverAttachments::empty(),
                },
            ));
    }

    pub(super) fn stop_locally_after_lost_receiver_ownership(
        &mut self,
        active: ActiveReceiverRun,
        boundary: Option<AgentObservationPhase>,
        category: &'static str,
    ) {
        self.log_receiver_observation(&active, boundary, category);
        if active.claim.job().attempt_kind() == crate::state::ReceiverAttemptKind::Recovery {
            let now = self.receiver_now_unix_ms();
            let pid = i32::try_from(std::process::id()).unwrap_or(0);
            match self.services.establish_receiver_spawned_recovery_cleanup(
                active.claim.job().id(),
                active.claim.job().token(),
                active.claim.claim().owner(),
                &active.attribution,
                pid,
                now,
            ) {
                Ok(crate::state::ReceiverRecoveryCleanupOutcome::Exact(effect)) => {
                    self.continue_receiver_cleanup(CleanupPendingReceiverRun {
                        active,
                        effect,
                        shutdown_complete: false,
                        artifacts_removed: false,
                        defer_once: false,
                    });
                }
                Ok(crate::state::ReceiverRecoveryCleanupOutcome::Changed) => {
                    super::super::diag::note("terminal", "spawned-cleanup-changed");
                    self.receiver.store_durable_run(
                        crate::tui::receiver::DurableReceiverRun::Active(active),
                    );
                }
                Err(error) => {
                    super::super::diag::failed("terminal-spawned-cleanup", error.as_ref());
                    self.receiver.store_durable_run(
                        crate::tui::receiver::DurableReceiverRun::Active(active),
                    );
                }
            }
            return;
        }
        self.remove_exact_receiver_tab(&active);
        self.cleanup_receiver_instance_files(active.attribution.instance());
    }

    fn remove_exact_receiver_tab(&mut self, active: &ActiveReceiverRun) {
        let old_handles = self.brain.projected_handles();
        let removed = self.brain.remove_receiver_run(active.tab_id);
        self.reconcile_brain_after_change(&old_handles);
        if removed.as_ref().is_some_and(|removed| {
            removed.job_id != active.claim.job().id()
                || removed.instance != active.attribution.instance()
        }) {
            self.log_receiver_observation(active, None, "tab-cleanup-identity-mismatch");
        }
    }
}
