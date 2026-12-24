//! The semantic facade shared by TUI and receiver agent callers.

pub(crate) mod bundle;
pub(crate) mod compatibility;
pub(crate) mod exit;
pub(crate) mod pending;
pub(crate) mod preparation;
pub(crate) mod readiness;

pub use exit::ChildExitObservation;

use std::sync::{Arc, RwLock};

use crate::{
    actor::ActorContext,
    agent::{
        AgentAction, AgentError, AgentFrontend, AgentObservationError, AgentObservationRequest,
        AgentObservationResult, AgentSession, CompletionStrategy, InputSequence, LaunchRequest,
        LaunchSpec,
    },
    workspace::WorkspaceContext,
};

/// Transport implementation owned by a live agent panel.
pub trait AgentTransport: Send {
    /// Start a child from a complete frontend launch spec.
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError>;

    /// Deliver an input sequence to the active frontend.
    fn send(&mut self, input: InputSequence) -> Result<(), AgentError>;

    /// Return the transport's current visible output.
    fn snapshot(&self) -> String;

    /// Whether the frontend child is still running.
    fn is_alive(&self) -> bool;

    /// Exact child exit observation when known; never infer refusal or clean
    /// exit from `is_alive() == false` alone.
    fn exit_observation(&self) -> ChildExitObservation {
        if self.is_alive() {
            ChildExitObservation::Running
        } else {
            ChildExitObservation::Unknown
        }
    }

    /// End the active frontend child and confirm that the exact child exited.
    fn shutdown(&mut self) -> Result<(), AgentError>;

    /// Terminal screen exposed by transports that render an interactive pane.
    fn terminal_screen(&self) -> Option<Arc<RwLock<vt100::Parser>>> {
        None
    }

    /// Resize an interactive terminal transport.
    fn resize(&mut self, _rows: u16, _cols: u16) {}

    /// Scroll an interactive terminal transport up through retained output.
    fn scroll_up(&mut self, _rows: usize) {}

    /// Scroll an interactive terminal transport down toward live output.
    fn scroll_down(&mut self, _rows: usize) {}

    /// Snap an interactive terminal transport to its live output.
    fn scroll_to_bottom(&mut self) {}

    /// Current interactive terminal row count.
    fn terminal_rows(&self) -> u16 {
        0
    }

    /// OS process ID of the active frontend child, when known.
    fn child_pid(&self) -> Option<u32> {
        None
    }
}

/// Frontend-neutral semantic control of one live agent.
pub struct AgentController {
    workspace: Arc<WorkspaceContext>,
    actor: ActorContext,
    frontend: Box<dyn AgentFrontend>,
    transport: Box<dyn AgentTransport>,
    active_bundle: Option<bundle::LaunchBundle>,
    shutdown: bool,
}

impl AgentController {
    /// Construct a controller from the selected configured frontend.
    #[must_use]
    pub fn configured(
        command: &crate::workspace::CommandContext,
        kind: crate::agent::AgentKind,
        actor: ActorContext,
        transport: Box<dyn AgentTransport>,
    ) -> Self {
        Self::new(
            Arc::clone(&command.workspace),
            actor,
            crate::agent::configured_frontend(command, kind),
            transport,
        )
    }

    pub(crate) fn configured_with_command(
        command: &crate::workspace::CommandContext,
        kind: crate::agent::AgentKind,
        configured_command: String,
        actor: ActorContext,
        transport: Box<dyn AgentTransport>,
    ) -> Self {
        Self::new(
            Arc::clone(&command.workspace),
            actor,
            crate::agent::configured_frontend_with_command(
                &command.workspace,
                kind,
                configured_command,
            ),
            transport,
        )
    }

    /// Construct a controller for an already resolved workspace with an explicit
    /// frontend command.
    #[must_use]
    pub fn for_workspace_with_command(
        workspace: Arc<WorkspaceContext>,
        kind: crate::agent::AgentKind,
        configured_command: String,
        actor: ActorContext,
        transport: Box<dyn AgentTransport>,
    ) -> Self {
        let frontend =
            crate::agent::configured_frontend_with_command(&workspace, kind, configured_command);
        Self::new(workspace, actor, frontend, transport)
    }

    /// Construct a controller bound to one workspace, actor, frontend, and transport.
    #[must_use]
    pub(crate) fn new(
        workspace: Arc<WorkspaceContext>,
        actor: ActorContext,
        frontend: Box<dyn AgentFrontend>,
        transport: Box<dyn AgentTransport>,
    ) -> Self {
        Self {
            workspace,
            actor,
            frontend,
            transport,
            active_bundle: None,
            shutdown: false,
        }
    }

    /// Check that the selected frontend can service facade operations.
    pub fn ensure_available(&self) -> Result<(), AgentError> {
        self.ensure_available_with(
            crate::agent::command_probe::Budget::default_now(),
            &crate::agent::command_probe::CancelToken::new(),
        )
    }

    /// Check frontend availability under a shared preparation `budget` and `cancel` token.
    pub(crate) fn ensure_available_with(
        &self,
        budget: crate::agent::command_probe::Budget,
        cancel: &crate::agent::command_probe::CancelToken,
    ) -> Result<(), AgentError> {
        self.ensure_available_for_mode_with(
            crate::agent::registry::LaunchMode::Interactive,
            budget,
            cancel,
        )
    }

    /// Check frontend availability for an explicit `LaunchMode` under a shared
    /// `budget` and `cancel` token without redundant double-probing.
    pub(crate) fn ensure_available_for_mode_with(
        &self,
        mode: crate::agent::registry::LaunchMode,
        budget: crate::agent::command_probe::Budget,
        cancel: &crate::agent::command_probe::CancelToken,
    ) -> Result<(), AgentError> {
        let result = match compatibility::decide_for_frontend(
            &self.workspace,
            &*self.frontend,
            mode,
            budget,
            cancel,
        ) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => self.frontend.ensure_available_with(budget, cancel),
            Err(error) => Err(error),
        };
        if let Err(error) = &result {
            crate::logging::log(format!(
                "agent ensure_available failed frontend={} error={error}",
                self.frontend.kind().as_str()
            ));
        }
        result
    }

    /// Run bounded, cancellable launch preparation without touching the transport.
    pub(crate) fn prepare_launch(
        &self,
        request: &LaunchRequest,
    ) -> Result<preparation::PreparedLaunch, AgentError> {
        preparation::Preparation::begin(&self.workspace, &self.actor, &*self.frontend, request)
    }

    /// Execute the fast spawn barrier for a previously prepared launch.
    pub(crate) fn spawn_prepared(
        &mut self,
        prepared: preparation::PreparedLaunch,
    ) -> Result<(), AgentError> {
        preparation::Preparation::spawn(
            prepared,
            &*self.frontend,
            &mut *self.transport,
            &mut self.active_bundle,
        )
    }

    /// Build a frontend launch spec and start it through the transport.
    ///
    /// # Errors
    ///
    /// Returns an error when the request context differs from this controller,
    /// the frontend rejects the request, or the transport cannot spawn it.
    pub fn launch(&mut self, request: &LaunchRequest) -> Result<(), AgentError> {
        let frontend = self.frontend.kind().as_str();
        let plan = match request.session_plan() {
            crate::agent::SessionPlan::Fresh(_) => "fresh",
            crate::agent::SessionPlan::Resume(_) => "resume",
        };
        let started = std::time::Instant::now();
        crate::logging::log(format!(
            "agent launch start frontend={frontend} plan={plan}"
        ));
        let result = (|| -> Result<(), AgentError> {
            let prepared = self.prepare_launch(request)?;
            self.spawn_prepared(prepared)
        })();
        let elapsed_ms = started.elapsed().as_millis();
        match &result {
            Ok(()) => crate::logging::log(format!(
                "agent launch ok frontend={frontend} plan={plan} elapsed_ms={elapsed_ms}"
            )),
            Err(error) => crate::logging::log(format!(
                "agent launch failed frontend={frontend} plan={plan} elapsed_ms={elapsed_ms} error={error}"
            )),
        }
        result
    }

    /// Type literal text into the active agent without submitting it.
    ///
    /// # Errors
    ///
    /// Returns an error when the transport cannot deliver the text.
    pub fn type_text(&mut self, text: &str) -> Result<(), AgentError> {
        self.transport
            .send(self.frontend.input_for(AgentAction::TypeText(text))?)
    }

    /// Forward frontend-neutral terminal bytes that are not a semantic submit.
    ///
    /// # Errors
    ///
    /// Returns an error when the transport cannot deliver the bytes.
    pub fn forward_terminal_input(&mut self, bytes: Vec<u8>) -> Result<(), AgentError> {
        self.transport.send(InputSequence::bytes(bytes))
    }

    /// Immediately submit the active agent input.
    ///
    /// # Errors
    ///
    /// Returns an error when the transport cannot deliver the frontend input.
    pub fn submit_now(&mut self) -> Result<(), AgentError> {
        self.transport
            .send(self.frontend.input_for(AgentAction::SubmitNow)?)
    }

    /// Queue non-blank text after the frontend's active turn.
    ///
    /// # Errors
    ///
    /// Returns [`AgentError::EmptyInput`] for blank text or an error when the
    /// transport cannot deliver the frontend input.
    pub fn queue_after_active_turn(&mut self, text: &str) -> Result<(), AgentError> {
        if text.trim().is_empty() {
            return Err(AgentError::EmptyInput);
        }
        let sequence = self
            .frontend
            .input_for(AgentAction::FollowUpAfterActiveTurn(text))?;
        let bytes = sequence.flattened();
        crate::logging::log(format!(
            "agent follow-up delivery: {} bytes in {} write(s) paste_opened={} paste_closed={}",
            bytes.len(),
            sequence.writes().len(),
            bytes.starts_with(b"\x1b[200~"),
            bytes.windows(6).any(|window| window == b"\x1b[201~"),
        ));
        self.transport.send(sequence)
    }

    /// Request a new session through the selected frontend.
    ///
    /// # Errors
    ///
    /// Returns an error when the transport cannot deliver the frontend input.
    pub fn start_new_session(&mut self) -> Result<(), AgentError> {
        let frontend = self.frontend.kind().as_str();
        let result = self
            .frontend
            .input_for(AgentAction::StartNewSession)
            .and_then(|input| self.transport.send(input));
        match &result {
            Ok(()) => {
                crate::logging::log(format!("agent start_new_session ok frontend={frontend}"));
            }
            Err(error) => crate::logging::log(format!(
                "agent start_new_session failed frontend={frontend} error={error}"
            )),
        }
        result
    }

    /// The selected frontend's completion mechanism.
    pub fn completion_strategy(&self) -> Result<CompletionStrategy, AgentError> {
        self.frontend.completion_strategy()
    }

    /// Returns the private lifecycle bundle directory of the active child, if any.
    #[must_use]
    pub(crate) fn active_lifecycle_dir(&self) -> Option<&std::path::Path> {
        self.active_bundle
            .as_ref()
            .map(bundle::LaunchBundle::lifecycle_dir)
    }

    /// The active frontend kind owned by this controller.
    #[must_use]
    pub(crate) fn frontend_kind(&self) -> crate::agent::AgentKind {
        self.frontend.kind()
    }

    /// Observe one content-free receiver lifecycle snapshot.
    pub fn observe(
        &self,
        request: &AgentObservationRequest,
    ) -> Result<AgentObservationResult, AgentObservationError> {
        self.observe_with_post_read(request, || {})
    }

    fn observe_with_post_read(
        &self,
        request: &AgentObservationRequest,
        post_read: impl FnOnce(),
    ) -> Result<AgentObservationResult, AgentObservationError> {
        crate::agent::observation::validate_controller_request(
            &self.workspace,
            &self.actor,
            self.frontend.kind(),
            request,
        )?;
        let result = self.frontend.observe(request)?;
        post_read();
        crate::agent::observation::validate_session_ownership(
            &self.workspace,
            &self.actor,
            self.frontend.kind(),
            request,
        )?;
        Ok(result)
    }

    #[cfg(test)]
    pub(crate) fn observe_with_post_read_hook(
        &self,
        request: &AgentObservationRequest,
        post_read: impl FnOnce(),
    ) -> Result<AgentObservationResult, AgentObservationError> {
        self.observe_with_post_read(request, post_read)
    }

    /// Snapshot the transport's visible output.
    pub fn snapshot(&self) -> Result<String, AgentError> {
        Ok(self.transport.snapshot())
    }

    /// Whether the selected frontend child is still running.
    pub fn is_alive(&self) -> Result<bool, AgentError> {
        Ok(self.transport.is_alive())
    }

    /// Exact child exit observation from the underlying transport.
    #[must_use]
    pub fn exit_observation(&self) -> ChildExitObservation {
        self.transport.exit_observation()
    }

    /// Whether this controller still holds an unstopped post-spawn failed-shutdown
    /// bundle that blocks duplicate launches and DB release until `shutdown()` succeeds.
    #[must_use]
    pub(crate) fn has_pending_cleanup(&self) -> bool {
        self.active_bundle
            .as_ref()
            .is_some_and(bundle::LaunchBundle::is_cleanup_pending)
    }

    /// Shut down the active child through its transport.
    pub fn shutdown(&mut self) -> Result<(), AgentError> {
        if self.shutdown {
            return Ok(());
        }
        let revoke_err = self
            .active_bundle
            .as_ref()
            .and_then(|bundle| bundle.revoke_grant().err());
        let frontend = self.frontend.kind().as_str();
        let started = std::time::Instant::now();
        let transport_result = self.transport.shutdown();
        let elapsed_ms = started.elapsed().as_millis();
        match &transport_result {
            Ok(()) => crate::logging::log(format!(
                "agent shutdown ok frontend={frontend} elapsed_ms={elapsed_ms}"
            )),
            Err(error) => crate::logging::log(format!(
                "agent shutdown failed frontend={frontend} elapsed_ms={elapsed_ms} error={error}"
            )),
        }
        if let Err(error) = transport_result {
            if let Some(bundle) = self.active_bundle.as_mut() {
                bundle.mark_cleanup_pending();
            }
            return Err(error);
        }
        if let Some(error) = revoke_err {
            if let Some(bundle) = self.active_bundle.as_mut() {
                bundle.mark_cleanup_pending();
            }
            return Err(error);
        }
        if let Some(bundle) = self.active_bundle.take()
            && let Err(boxed) = bundle.confirm_exit_and_cleanup()
        {
            let (mut retained, error) = *boxed;
            retained.mark_cleanup_pending();
            self.active_bundle = Some(retained);
            return Err(error);
        }
        self.shutdown = true;
        Ok(())
    }

    /// The selected frontend kind.
    #[must_use]
    pub fn kind(&self) -> crate::agent::AgentKind {
        self.frontend.kind()
    }

    /// Immutable initiating actor and channel bound to this controller.
    #[must_use]
    pub const fn actor(&self) -> &ActorContext {
        &self.actor
    }

    /// Whether a known frontend session can be resumed.
    pub fn resume_candidate_exists(&self, session: &AgentSession) -> Result<bool, AgentError> {
        self.resume_candidate_exists_with(
            session,
            crate::agent::command_probe::Budget::default_now(),
            &crate::agent::command_probe::CancelToken::new(),
        )
    }

    /// Same as `resume_candidate_exists`, sharing an existing preparation `budget` and `cancel`.
    pub(crate) fn resume_candidate_exists_with(
        &self,
        session: &AgentSession,
        budget: crate::agent::command_probe::Budget,
        cancel: &crate::agent::command_probe::CancelToken,
    ) -> Result<bool, AgentError> {
        let frontend = self.frontend.kind().as_str();
        let result = (|| {
            let checked = compatibility::decide_for_frontend(
                &self.workspace,
                &*self.frontend,
                crate::agent::registry::LaunchMode::Interactive,
                budget,
                cancel,
            )?;
            let pinned = if let Some((_, checked_cmd)) = checked {
                checked_cmd.recheck_fast(budget.effective_end(), cancel)?;
                Some(checked_cmd.pinned_command())
            } else {
                self.frontend.ensure_available_with(budget, cancel)?;
                None
            };
            self.frontend.resume_candidate_exists_pinned_with(
                session,
                pinned.as_deref(),
                budget,
                cancel,
            )
        })();
        match &result {
            Ok(exists) => crate::logging::log(format!(
                "agent resume_candidate_exists frontend={frontend} exists={exists}"
            )),
            Err(error) => crate::logging::log(format!(
                "agent resume_candidate_exists failed frontend={frontend} error={error}"
            )),
        }
        result
    }

    /// Stable response artifact identity for a frontend session.
    pub fn response_id(&self, session: &AgentSession) -> Result<String, AgentError> {
        self.frontend.response_id(session)
    }

    /// Whether the selected frontend can resume a completed receiver session.
    pub fn can_resume_response_session(&self, session: &AgentSession) -> Result<bool, AgentError> {
        let budget = crate::agent::command_probe::Budget::default_now();
        let cancel = crate::agent::command_probe::CancelToken::new();
        let checked = compatibility::decide_for_frontend(
            &self.workspace,
            &*self.frontend,
            crate::agent::registry::LaunchMode::Interactive,
            budget,
            &cancel,
        )?;
        let pinned = if let Some((_, checked_cmd)) = checked {
            checked_cmd.recheck_fast(budget.effective_end(), &cancel)?;
            Some(checked_cmd.pinned_command())
        } else {
            self.frontend.ensure_available_with(budget, &cancel)?;
            None
        };
        self.frontend
            .can_resume_response_session_pinned(session, pinned.as_deref())
    }

    /// Terminal screen for rendering an interactive transport.
    pub fn terminal_screen(&self) -> Result<Option<Arc<RwLock<vt100::Parser>>>, AgentError> {
        Ok(self.transport.terminal_screen())
    }

    /// Resize the interactive transport.
    pub fn resize(&mut self, rows: u16, cols: u16) -> Result<(), AgentError> {
        self.transport.resize(rows, cols);
        Ok(())
    }

    /// Scroll the interactive transport up.
    pub fn scroll_up(&mut self, rows: usize) -> Result<(), AgentError> {
        self.transport.scroll_up(rows);
        Ok(())
    }

    /// Scroll the interactive transport down.
    pub fn scroll_down(&mut self, rows: usize) -> Result<(), AgentError> {
        self.transport.scroll_down(rows);
        Ok(())
    }

    /// Snap the interactive transport to live output.
    pub fn scroll_to_bottom(&mut self) -> Result<(), AgentError> {
        self.transport.scroll_to_bottom();
        Ok(())
    }

    /// Current interactive terminal row count.
    pub fn terminal_rows(&self) -> Result<u16, AgentError> {
        Ok(self.transport.terminal_rows())
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod instructions_tests;
