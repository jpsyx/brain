use std::sync::Arc;

use anyhow::{Context as _, Result};

use crate::agent::{
    AgentSession, HookMetadata, LaunchRequest, SessionPlan, SessionScope,
    SessionStore,
};
use crate::manual_session::{ManualSessionId, ManualSessionName, ManualSessionRecord};
use crate::tui::App;
use crate::tui::model::{BrainTab, SessionTabId};

pub(crate) enum ManualLaunchTarget {
    Main,
    Additional {
        record: ManualSessionRecord,
        tab_id: Option<SessionTabId>,
    },
}

fn transport(app: &mut App, target: &ManualLaunchTarget) -> Box<dyn crate::agent::AgentTransport> {
    #[cfg(test)]
    {
        let injected = match target {
            ManualLaunchTarget::Main => app.brain.take_brain_transport(),
            ManualLaunchTarget::Additional { .. } => app.brain.take_manual_transport(),
        };
        if let Some(injected) = injected {
            return injected;
        }
    }
    #[cfg(not(test))]
    let _ = (app, target);
    Box::new(crate::pty_pane::PtyPane::new(24, 80))
}

impl App {
    pub(crate) fn start_default_manual_session(&mut self) {
        let open_titles: Vec<String> =
            std::iter::once(crate::manual_session::MAIN_SESSION_TITLE.to_owned())
                .chain(
                    self.brain
                        .manual_session_rows()
                        .into_iter()
                        .map(|row| row.title),
                )
                .collect();
        loop {
            let random = uuid::Uuid::new_v4();
            let suffix: String = random.as_bytes()[..3]
                .iter()
                .map(|byte| char::from(b'a' + (byte % 26)))
                .collect();
            let title = format!("{}-{suffix}", self.context.workspace().name().as_str());
            if let Ok(name) = ManualSessionName::parse(&title, &open_titles) {
                self.start_manual_session(name);
                return;
            }
        }
    }

    pub(crate) fn start_manual_session(&mut self, name: ManualSessionName) {
        let result = self.new_manual_session_record(name).and_then(|record| {
            self.schedule_manual_launch(
                ManualLaunchTarget::Additional {
                    record,
                    tab_id: None,
                },
                None,
                true,
            )
        });
        if let Err(error) = result {
            self.report_manual_launch_error(&error);
        }
    }

    pub(in crate::tui) fn manual_session_scope(&self) -> SessionScope {
        SessionScope::new(
            self.context.agent_kind(),
            self.context.workspace().id(),
            crate::actor::ActorContext::follow_up(self.brain.interactive_actor()),
        )
    }

    fn new_manual_session_record(&self, name: ManualSessionName) -> Result<ManualSessionRecord> {
        let position = self
            .services
            .manual_sessions(&self.manual_session_scope())?
            .iter()
            .map(|record| record.position)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .context("manual session position exhausted")?;
        Ok(ManualSessionRecord::additional(
            ManualSessionId::new(),
            AgentSession::new(uuid::Uuid::new_v4().to_string())?,
            name,
            position,
        ))
    }

    pub(in crate::tui) fn report_manual_launch_error(&mut self, error: &anyhow::Error) {
        let diagnostic = error
            .downcast_ref::<crate::agent::AgentError>()
            .filter(|error| {
                matches!(
                    error,
                    crate::agent::AgentError::ConversationOpen { .. }
                        | crate::agent::AgentError::ConversationProtected { .. }
                        | crate::agent::AgentError::OwnershipUnavailable(_)
                )
            })
            .map_or_else(
                || format!("{error:#}"),
                |error| error.log_detail().into_owned(),
            );
        crate::logging::log(format!("manual session launch failed: {diagnostic}"));
        let mut next = "Choose";
        let reason = match error.downcast_ref::<crate::agent::AgentError>() {
            Some(crate::agent::AgentError::WorkspaceSyncBusy) => {
                "Your workspace is syncing. Wait for it to finish, then try again.".to_owned()
            }
            Some(crate::agent::AgentError::WorkspaceSyncInterrupted(_)) => {
                crate::logging::log(format!(
                    "manual session recovery: brain sync --pull -w {} (or brain sync repair -w {})",
                    self.context.workspace().name(),
                    self.context.workspace().name()
                ));
                "Workspace sync did not finish. Complete the sync before starting another session."
                    .to_owned()
            }
            Some(crate::agent::AgentError::NoAnswer(_)) => {
                next = if self.brain.failed_sessions().entries().is_empty() {
                    "Try again, or choose"
                } else {
                    "Choose 'Retry failed session' to try again, or"
                };
                "It is installed but did not answer in time, so this computer may be busy.".to_owned()
            }
            Some(error @ (crate::agent::AgentError::ConversationOpen { .. }
                | crate::agent::AgentError::ConversationProtected { .. }
                | crate::agent::AgentError::OwnershipUnavailable(_))) => error.to_string(),
            Some(crate::agent::AgentError::Frontend(message)) => message.clone(),
            _ => "The session could not be opened.".to_owned(),
        };
        self.status.set_error_with_diagnostic(format!(
            "{} could not start. {reason} {next} 'Show brain logs' for details.",
            self.context.agent_kind().label()
        ), &diagnostic);
    }

    pub(in crate::tui) fn launch_manual_session(
        &mut self,
        target: ManualLaunchTarget,
        prompt: Option<&str>,
    ) -> Result<()> {
        self.schedule_manual_launch(target, prompt, false)
    }

    pub(in crate::tui) fn schedule_manual_launch(
        &mut self,
        target: ManualLaunchTarget,
        prompt: Option<&str>,
        select_on_ready: bool,
    ) -> Result<()> {
        let budget = crate::agent::Budget::default_now();
        let capability_plan = self
            .launch_capability_plan()
            .context("agent capabilities are invalid")?;
        let actor = crate::actor::ActorContext::follow_up(self.brain.interactive_actor());
        let transport = transport(self, &target);
        let controller = self.controller_for_transport(actor.clone(), transport);
        let scope = self.manual_session_scope();
        let records = self.services.manual_sessions(&scope)?;
        let id = match &target {
            ManualLaunchTarget::Main => self.brain.main_manual_session_id().clone(),
            ManualLaunchTarget::Additional { record, .. } => record.id.clone(),
        };
        let saved_from_db = records.iter().find(|record| record.id == id).cloned();
        let main_plan = matches!(target, ManualLaunchTarget::Main).then(|| {
            super::history::plan_main_open(self.brain.main_history(), saved_from_db.as_ref())
        });
        let saved = match &main_plan {
            Some(super::history::MainOpenPlan::ReuseReserved(reservation)) => {
                Some(reservation.record.clone())
            }
            Some(super::history::MainOpenPlan::ResumeSaved(record)) => Some(record.clone()),
            Some(
                super::history::MainOpenPlan::FirstAdoptionScan
                | super::history::MainOpenPlan::FreshAfterClosedUnbound,
            ) => None,
            None => saved_from_db,
        };
        let saved_refused = saved
            .as_ref()
            .is_some_and(|record| self.brain.resume_was_refused(record.agent_session.as_str()));
        let mut initial_skipped_missing = false;
        let recency_candidates: Vec<AgentSession> = if matches!(
            main_plan,
            Some(super::history::MainOpenPlan::FirstAdoptionScan)
        ) {
            let mut out = Vec::new();
            for candidate in SessionStore::sessions_by_recency(&self.services, &scope) {
                if records
                    .iter()
                    .any(|record| record.agent_session.as_str() == candidate)
                {
                    continue;
                }
                let Ok(session) = AgentSession::new(&candidate) else {
                    continue;
                };
                if self.brain.resume_was_refused(&candidate) {
                    initial_skipped_missing = true;
                    continue;
                }
                out.push(session);
            }
            out
        } else {
            Vec::new()
        };

        let pending_target = match &target {
            ManualLaunchTarget::Main => crate::tui::state::PendingLaunchTarget::Main,
            ManualLaunchTarget::Additional { record, .. } => {
                crate::tui::state::PendingLaunchTarget::Additional(record.id.as_str().to_owned())
            }
        };
        let workspace = Arc::clone(&self.context.command().workspace);
        let ownership = self.context.ownership();
        let access_mode = self.context.access_mode();
        let state_db_path = self.context.state_db_path().display().to_string();
        let responses_dir = self
            .context
            .workspace()
            .paths()
            .responses_dir()
            .display()
            .to_string();
        let prompt_owned = prompt.map(str::to_owned);
        if let Some(_existing_gen) = self.brain.preflight_pending_launch(&pending_target)? {
            if select_on_ready {
                let _ = self.select_brain_tab(BrainTab::Main);
            }
            return Ok(());
        }
        let (handle, launch_generation, _newly_admitted) =
            self.admit_manual_launch(&target, select_on_ready)?;

        let schedule_result = self.brain.schedule_admitted_pending_launch(
            pending_target.clone(),
            launch_generation,
            move |cancel| {
            let mut skipped_missing = initial_skipped_missing;
            let mut resumed_session_id = None;
            let mut response_id = None;
            if let Some(record) = &saved {
                if !saved_refused
                    && controller.resume_candidate_exists_with(
                        &record.agent_session,
                        budget,
                        &cancel,
                    )?
                {
                    response_id = Some(controller.response_id(&record.agent_session)?);
                    resumed_session_id = Some(record.agent_session.as_str().to_owned());
                } else {
                    controller.check_fresh_fallback(&record.agent_session)?;
                    skipped_missing = true;
                }
            } else if matches!(target, ManualLaunchTarget::Main) {
                for session in &recency_candidates {
                    if !controller.resume_candidate_exists_with(session, budget, &cancel)? {
                        skipped_missing = true;
                        continue;
                    }
                    response_id = Some(controller.response_id(session)?);
                    resumed_session_id = Some(session.as_str().to_owned());
                    break;
                }
            }
            let fresh = match &target {
                ManualLaunchTarget::Additional { record, .. } if saved.is_none() => {
                    record.agent_session.clone()
                }
                _ => AgentSession::new(uuid::Uuid::new_v4().to_string())
                    .map_err(|error| crate::agent::AgentError::Frontend(error.to_string()))?,
            };
            let resumed_agent_session = resumed_session_id
                .as_deref()
                .map(AgentSession::new)
                .transpose()
                .map_err(|error| crate::agent::AgentError::Frontend(error.to_string()))?;
            let session_plan = SessionPlan::decide(resumed_agent_session, fresh);
            let response_id =
                response_id.map_or_else(|| controller.response_id(session_plan.session()), Ok)?;
            let pid = std::process::id();
            let hooks = HookMetadata::new(vec![
                ("BRAIN_INSTANCE_ID".to_owned(), id.as_str().to_owned()),
                ("BRAIN_PID".to_owned(), pid.to_string()),
                ("BRAIN_STATE_DB".to_owned(), state_db_path),
                ("BRAIN_RESPONSE_ID".to_owned(), response_id.clone()),
                ("BRAIN_RESPONSE_DIR".to_owned(), responses_dir),
            ]);
            let (role, title) = match &target {
                ManualLaunchTarget::Main => (
                    crate::ownership::model::SessionRole::Main,
                    crate::manual_session::MAIN_SESSION_TITLE,
                ),
                ManualLaunchTarget::Additional { record, .. } => (
                    crate::ownership::model::SessionRole::Additional,
                    record.name.as_str(),
                ),
            };
            let mut request = LaunchRequest::from_trusted_context(
                workspace,
                actor,
                session_plan,
                prompt_owned,
                access_mode,
            )
            .with_session_role(role, title)
            .with_launch_generation(launch_generation)
            .with_hook_metadata(hooks)
            .with_preparation_controls(budget, cancel);
            if let Some(plan) = capability_plan {
                request = request.with_capability_plan(plan);
            }
            let prepared_launch = controller.prepare_launch(&request)?;
            if resumed_session_id.is_some() {
                // Preparing the machine claim may have cleared a leftover owner.
                crate::tui::app_ownership::reap_workspace_locks(
                    request.workspace(),
                    ownership.as_ref(),
                )
                .map_err(|error| {
                    crate::logging::log(format!(
                        "locks were not freed before reopening a saved session: {error}"
                    ));
                    crate::agent::AgentError::Frontend(
                        "Brain could not check the workspace session locks. Try again.".into(),
                    )
                })?;
            }
            Ok(crate::tui::state::PendingLaunchOutcome::Manual(Box::new(
                crate::tui::state::SettledManualLaunch {
                    handle,
                    target,
                    request,
                    controller,
                    prepared: prepared_launch,
                    response_id,
                    resumed_session_id,
                    skipped_missing,
                    select_on_ready,
                },
            )))
        });
        if let Err(error) = schedule_result {
            self.rollback_failed_launch_admission(&pending_target);
            return Err(error.into());
        }
        #[cfg(test)]
        if self.brain.deterministic_pending_drain() {
            self.drain_pending_launches_for_test();
        }
        Ok(())
    }
}
