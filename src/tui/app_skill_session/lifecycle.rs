//! Starting, closing, and auto-closing a skill-session tab.
//!
//! The tab *strip* (which tab is showable, the `Alt+<digit>` slots, the cycle)
//! lives in the parent module; this file owns the session's life: launching an
//! ephemeral untracked controller seeded with the session's prompt plus the
//! completion protocol, tearing one down, and the per-tick poll that closes a tab
//! when its run signals completion or its child exits.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Tokens whose unmet-`require` hold was already logged. The completion
/// poll runs every tick, so a held signal logs once, not once per tick.
static REPORTED_UNMET_REQUIRE: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
/// Edge trigger for the legacy-sync lock probe, also polled per tick while
/// skill starts are pending.
static LEGACY_SYNC_PROBE_FAILING: AtomicBool = AtomicBool::new(false);

fn log_unmet_require_once(token: &str, title: &str, unmet: usize, total: usize) {
    let reported = REPORTED_UNMET_REQUIRE.get_or_init(|| Mutex::new(HashSet::new()));
    let first = reported
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(token.to_owned());
    if first {
        crate::logging::log(format!(
            "skill session {title}: completion signal held unmet_require={unmet}/{total}"
        ));
    }
}

fn forget_unmet_require(token: &str) {
    if let Some(reported) = REPORTED_UNMET_REQUIRE.get() {
        reported
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(token);
    }
}

#[cfg(test)]
use crate::agent::AgentController;
use crate::agent::{AgentSession, HookMetadata, LaunchRequest, SessionPlan};
use crate::pty_pane::PtyPane;
use crate::skill_session::{SkillSessionKey, SkillSessionSpec};
use crate::tui::App;
use crate::tui::modal_state::FlashKind;
use crate::tui::model::{BrainTab, SessionTabId};

#[cfg(not(test))]
fn session_done_url(app: &App) -> anyhow::Result<String> {
    let record = crate::server::lifecycle::ServerClient::default().connect_existing()?;
    Ok(app.context.session_done_url(record.port))
}

#[cfg(test)]
fn session_done_url(app: &mut App) -> anyhow::Result<String> {
    if let Some(url) = app.brain.take_session_done_url() {
        return Ok(url);
    }
    let record = crate::server::lifecycle::ServerClient::default().connect_existing()?;
    Ok(app.context.session_done_url(record.port))
}

#[cfg(not(test))]
fn session_transport(_app: &mut App) -> Box<dyn crate::agent::AgentTransport> {
    Box::new(PtyPane::new(24, 80))
}

#[cfg(test)]
fn session_transport(app: &mut App) -> Box<dyn crate::agent::AgentTransport> {
    if let Some(transport) = app.brain.take_session_transport() {
        return transport;
    }
    Box::new(PtyPane::new(24, 80))
}

impl App {
    /// Start the builtin daily-triage skill session. The Yes-path of the startup
    /// nudge; equivalent to its command-palette row.
    pub(crate) fn open_triage_tab(&mut self) {
        self.open_skill_session(&SkillSessionSpec::daily_triage());
    }

    /// Start a skill session by definition (the palette's "Run …" row).
    pub(crate) fn run_skill_session(&mut self, key: SkillSessionKey) {
        let Some(spec) = self
            .available_skill_sessions()
            .into_iter()
            .find(|spec| spec.key == key)
        else {
            crate::logging::log(format!("skill session {key:?} is no longer configured"));
            return;
        };
        self.open_skill_session(&spec);
    }

    /// Open a skill session's tab: attach to the TUI-owned shared process, spawn
    /// a fresh *untracked* session seeded with the session's prompt plus the
    /// completion protocol, and focus it. An already-running session is focused
    /// rather than started twice. Falls back to sending the prompt to the main
    /// session if the live completion route is unavailable, so the run still
    /// happens.
    pub(crate) fn open_skill_session(&mut self, spec: &SkillSessionSpec) {
        self.open_skill_session_with_focus(spec, true);
    }

    fn open_skill_session_with_focus(&mut self, spec: &SkillSessionSpec, focus: bool) {
        if let Some(id) = self.brain.skill_session_id(spec.key) {
            if focus {
                self.select_brain_tab(BrainTab::Session(id));
            }
            return;
        }
        if self.brain.has_pending_skill_key(spec.key) {
            if focus {
                self.status.set_flash(FlashKind::Info(format!(
                    "{} is already waiting for workspace sync",
                    spec.title
                )));
            }
            return;
        }

        let done_url = match session_done_url(self) {
            Ok(url) => url,
            Err(error) => {
                crate::logging::log(format!(
                    "skill session: brain server unavailable ({error}); running inline"
                ));
                self.send_brain_prompt(&spec.prompt);
                return;
            }
        };

        let token = uuid::Uuid::new_v4().to_string();
        // Drop any stale signal for this token's slot before the tab exists, so
        // nothing left behind can close the tab we're about to open.
        crate::skill_session::signal::clear(self.context.workspace(), &token);

        let session =
            AgentSession::new(uuid::Uuid::new_v4().to_string()).expect("generated session id");
        let capability_plan = match self.launch_capability_plan() {
            Ok(plan) => plan,
            Err(error) => {
                crate::logging::log(format!(
                    "skill session capability resolution failed: {error}"
                ));
                self.status.set_flash(FlashKind::Error(format!(
                    "agent capabilities are invalid: {error}"
                )));
                return;
            }
        };
        let mut request = LaunchRequest::from_trusted_context(
            Arc::clone(&self.context.command().workspace),
            self.brain.interactive_actor().clone(),
            SessionPlan::fresh(session),
            Some(crate::skill_session::prompt::launch_prompt(&spec.prompt)),
            self.context.access_mode(),
        )
        .with_session_role(
            crate::ownership::model::SessionRole::Skill,
            spec.title.clone(),
        );
        if let Some(plan) = capability_plan {
            request = request.with_capability_plan(plan);
        }
        request = request.with_hook_metadata(HookMetadata::new(vec![
            (
                crate::skill_session::prompt::DONE_URL_ENV.to_owned(),
                done_url,
            ),
            (
                crate::skill_session::prompt::TOKEN_ENV.to_owned(),
                token.clone(),
            ),
        ]));
        let transport = session_transport(self);
        let controller =
            self.controller_for_transport(self.brain.interactive_actor().clone(), transport);
        let budget = crate::agent::Budget::default_now();
        let pending_target = crate::tui::state::PendingLaunchTarget::Skill(spec.key);
        match self.brain.preflight_pending_launch(&pending_target) {
            Ok(Some(_)) => {
                if let Some(entry) = self
                    .brain
                    .admissions()
                    .find_by_kind(&crate::tui::state::AdmissionKind::Skill(spec.key))
                {
                    let tab = entry.handle.tab;
                    let _ = self.select_brain_tab(tab);
                }
                return;
            }
            Ok(None) => {}
            Err(error) => {
                self.handle_failed_skill_launch(spec, &token, error);
                return;
            }
        }
        let (_handle, launch_generation) =
            match self.admit_skill_launch_with_focus(spec.key, &spec.title, focus) {
                Ok(admitted) => admitted,
                Err(error) => {
                    self.handle_failed_skill_launch(
                        spec,
                        &token,
                        crate::agent::AgentError::Frontend(error.to_string()),
                    );
                    return;
                }
            };
        let capability = self.context.server_local_capability_id();
        if let Err(error) = crate::skill_session::signal::register_slot(
            self.context.workspace(),
            &token,
            launch_generation,
            &capability,
        ) {
            self.rollback_failed_launch_admission(&pending_target);
            self.handle_failed_skill_launch(
                spec,
                &token,
                crate::agent::AgentError::Frontend(format!(
                    "skill signal slot registration failed: {error}"
                )),
            );
            return;
        }
        self.brain
            .record_pending_skill_token(spec.key, token.clone());
        let request = request.with_launch_generation(launch_generation);
        let token_for_err = token.clone();
        let spec_owned = spec.clone();
        if let Err(error) = self.brain.schedule_admitted_pending_launch(
            pending_target.clone(),
            launch_generation,
            move |cancel| {
                let controlled_request = request.with_preparation_controls(budget, cancel);
                match controller.prepare_launch(&controlled_request) {
                    Ok(prepared) => Ok(crate::tui::state::PendingLaunchOutcome::Skill(Box::new(
                        crate::tui::state::SettledSkillLaunch {
                            spec: spec_owned,
                            token,
                            focus,
                            controller,
                            prepared,
                        },
                    ))),
                    Err(error) => Ok(crate::tui::state::PendingLaunchOutcome::SkillFailed {
                        spec: spec_owned,
                        token,
                        error,
                    }),
                }
            },
        ) {
            self.rollback_failed_launch_admission(&pending_target);
            self.handle_failed_skill_launch(spec, &token_for_err, error);
            #[cfg(test)]
            return;
        }
        #[cfg(test)]
        if self.brain.deterministic_pending_drain() {
            self.drain_pending_launches_for_test();
        }
    }

    pub(in crate::tui) fn finish_prepared_skill_launch(
        &mut self,
        settled: crate::tui::state::SettledSkillLaunch,
    ) {
        let crate::tui::state::SettledSkillLaunch {
            spec,
            token,
            focus,
            mut controller,
            prepared,
        } = settled;
        let _ = self.brain.take_pending_skill_token(spec.key);
        match controller.spawn_prepared(prepared) {
            Ok(()) => {
                if let Err(error) = self.attach_skill_controller(
                    spec.key,
                    spec.title.clone(),
                    token.clone(),
                    controller,
                    focus,
                ) {
                    crate::logging::log(format!("skill session tab allocation failed: {error}"));
                    self.rollback_failed_launch_admission(
                        &crate::tui::state::PendingLaunchTarget::Skill(spec.key),
                    );
                    crate::skill_session::signal::clear(self.context.workspace(), &token);
                    self.status.set_flash(FlashKind::Error(format!(
                        "{} could not open: {error}",
                        spec.title
                    )));
                    return;
                }
                self.brain
                    .failed_sessions_mut()
                    .clear_target(&crate::tui::state::FailedSessionTarget::Skill(spec.key));
                self.status.clear_alert();
                crate::logging::log(format!(
                    "skill session opened title={} agent={}",
                    spec.title,
                    self.context.agent_kind().label()
                ));
            }
            Err(error) => {
                let shutdown_failed = controller.shutdown().is_err();
                if shutdown_failed || controller.has_pending_cleanup() {
                    // D48 M2-F4: retain unstopped skill controller + owner.lock
                    // bundle keyed by SkillSessionKey so duplicate launches for
                    // the same skill are blocked until shutdown confirms exit.
                    self.brain.retain_failed_controller(
                        crate::tui::state::RetainedFailedController {
                            target: crate::tui::state::PendingLaunchTarget::Skill(spec.key),
                            controller,
                            manual_cleanup: None,
                        },
                    );
                }
                self.rollback_failed_launch_admission(
                    &crate::tui::state::PendingLaunchTarget::Skill(spec.key),
                );
                self.handle_failed_skill_launch(&spec, &token, error);
            }
        }
    }

    pub(in crate::tui) fn handle_failed_skill_launch(
        &mut self,
        spec: &crate::skill_session::SkillSessionSpec,
        token: &str,
        error: crate::agent::AgentError,
    ) {
        match error {
            crate::agent::AgentError::WorkspaceSyncBusy => {
                crate::logging::log(format!(
                    "skill session {} deferred: workspace sync busy",
                    spec.title
                ));
                forget_unmet_require(token);
                crate::skill_session::signal::clear(self.context.workspace(), token);
                self.brain.defer_skill_start(spec);
                self.status.set_flash(FlashKind::Info(format!(
                    "{} is waiting for workspace sync; it will start automatically",
                    spec.title
                )));
            }
            error => {
                // The tab was never added, so whatever is showing stays showing;
                // only the flash reports the failure.
                crate::logging::log(format!(
                    "skill session start failed: {}",
                    error.log_detail()
                ));
                forget_unmet_require(token);
                crate::skill_session::signal::clear(self.context.workspace(), token);
                self.brain.failed_sessions_mut().record(
                    crate::tui::state::FailedSessionTarget::Skill(spec.key),
                    spec.title.clone(),
                    "Skill session could not start",
                );
                self.status.set_flash(FlashKind::Error(format!(
                    "{} could not start: {error}",
                    spec.title
                )));
            }
        }
    }

    /// Close one skill-session tab: shut down its PTY (killing the ephemeral
    /// session), clear its pending signal, and reload the CSVs (a run may have
    /// mutated tasks/habits). Returns `false` when the shutdown failed and the
    /// controller stays retained, so callers must not report success.
    pub(in crate::tui) fn finish_refused_skill_session(
        &mut self,
        handle: crate::tui::model::SessionHandle,
    ) {
        let crate::tui::model::BrainTab::Session(id) = handle.tab else {
            return;
        };
        if let Some(removed) = self.brain.detach_skill_session(id) {
            forget_unmet_require(&removed.token);
            crate::skill_session::signal::clear(self.context.workspace(), &removed.token);
            self.brain.admissions_mut().mark_stopped(handle);
            self.reload_after_brain();
        }
    }

    pub(crate) fn close_skill_session(&mut self, id: SessionTabId) -> bool {
        if self
            .brain
            .is_refused_stopping(crate::tui::model::BrainTab::Session(id))
        {
            return false;
        }
        let old_handles = self.brain.projected_handles();
        let Some(mut removed) = self.brain.remove_skill_session(id) else {
            // Handle closing a still-Starting skill admission cleanly and
            // retire its registered live signal slot so late POSTs are ignored.
            if let Some(admission) = self.brain.admissions().find_by_tab(BrainTab::Session(id))
                && let crate::tui::state::AdmissionKind::Skill(key) = admission.kind
            {
                let target = crate::tui::state::PendingLaunchTarget::Skill(key);
                self.brain.cancel_pending_target(&target);
                if let Some(token) = self.brain.take_pending_skill_token(key) {
                    forget_unmet_require(&token);
                    crate::skill_session::signal::clear(self.context.workspace(), &token);
                }
                self.rollback_failed_launch_admission(&target);
            }
            return true;
        };
        let shutdown_failure = match removed.controller.shutdown() {
            Ok(()) if removed.controller.has_pending_cleanup() => {
                Some("session controller still has pending cleanup".to_owned())
            }
            Ok(()) => None,
            Err(error) => {
                crate::logging::log(format!(
                    "skill session tab close shutdown failed error={error}"
                ));
                Some(error.to_string())
            }
        };
        if shutdown_failure.is_some() {
            self.brain
                .retain_failed_controller(crate::tui::state::RetainedFailedController {
                    target: crate::tui::state::PendingLaunchTarget::Skill(removed.key),
                    controller: removed.controller,
                    manual_cleanup: None,
                });
        }
        forget_unmet_require(&removed.token);
        match &shutdown_failure {
            None => crate::logging::log("skill session tab closed"),
            Some(detail) => crate::logging::log(format!(
                "skill session tab removed with its controller retained detail={detail}"
            )),
        }
        crate::skill_session::signal::clear(self.context.workspace(), &removed.token);
        self.reconcile_brain_after_change(&old_handles);
        self.reload_after_brain();
        let closed = shutdown_failure.is_none();
        if let Some(detail) = shutdown_failure {
            self.status
                .set_error(format!("session could not close: {detail}"));
        }
        closed
    }

    /// Attach an already-built controller as a skill-session tab (tests only).
    #[cfg(test)]
    pub(crate) fn insert_test_skill_session(
        &mut self,
        key: SkillSessionKey,
        title: &str,
        token: &str,
        controller: AgentController,
    ) -> SessionTabId {
        let id = self
            .brain
            .add_skill_session(key, title.to_owned(), token.to_owned(), controller)
            .expect("test skill-session tab identity");
        let handles = self.brain.projected_handles();
        self.shell.select_brain_tab(BrainTab::Session(id), &handles);
        id
    }

    /// The workspace's configured skill sessions, as if read from env (tests
    /// only — the real value is read once at startup).
    #[cfg(test)]
    pub(crate) fn set_test_configured_skill_sessions(&mut self, configured: serde_json::Value) {
        self.brain.set_configured_skill_sessions(configured);
    }

    /// Whether a legacy sync owns the workspace, so a queued skill session
    /// waits. Never for a workspace whose sync needs no quiet.
    fn legacy_sync_active(&self) -> bool {
        let workspace = self.context.workspace();
        if !crate::sync::v2::quiet::needs_quiet(workspace) {
            return false;
        }
        match crate::sync::lock::is_active(&workspace.paths().sync_lock()) {
            Ok(active) => {
                if LEGACY_SYNC_PROBE_FAILING.swap(false, Ordering::Relaxed) {
                    crate::logging::log("skill session sync lock probe recovered");
                }
                active
            }
            Err(error) => {
                if !LEGACY_SYNC_PROBE_FAILING.swap(true, Ordering::Relaxed) {
                    crate::logging::log(format!(
                        "skill session sync lock probe failed error={}",
                        crate::logging::format_error_chain(&error)
                    ));
                }
                false
            }
        }
    }

    /// One event-loop tick of the skill-session auto-close. No-op with no tabs
    /// open. Closes a tab when its ephemeral session exits on its own, or when
    /// its run's completion signal arrives carrying that tab's one-time token (a
    /// signal for another tab, or a stale one from an earlier run, is ignored).
    pub(crate) fn tick_skill_sessions(&mut self) {
        if self.brain.has_pending_skill_starts() && !self.legacy_sync_active() {
            for spec in self.brain.take_pending_skill_starts() {
                self.open_skill_session_with_focus(&spec, false);
            }
        }
        let mut exited = Vec::new();
        let mut completed = Vec::new();
        for session in self.brain.skill_session_observations() {
            if session.exited {
                exited.push((session.id, session.title));
                continue;
            }
            let Some(signal) =
                crate::skill_session::signal::read_signal(self.context.workspace(), &session.token)
            else {
                continue;
            };
            // The token matches, but the run declared output artifacts (a
            // printable, a report, …) that must exist first. Hold the signal —
            // leave the file, keep the tab open — and re-check next tick, so a
            // premature POST can't close the tab before those outputs land. An
            // empty `require` list closes immediately. Required paths
            // themselves never reach the log; only the unmet count does.
            if crate::skill_session::signal::ready_to_close(&signal.require, |p| {
                std::path::Path::new(p).exists()
            }) {
                completed.push((session.id, session.title));
            } else {
                let unmet = signal
                    .require
                    .iter()
                    .filter(|p| !std::path::Path::new(p.as_str()).exists())
                    .count();
                log_unmet_require_once(&session.token, &session.title, unmet, signal.require.len());
            }
        }
        for (id, title) in exited {
            crate::logging::log(format!("skill session {title}: session exited; closing"));
            self.close_skill_session(id);
        }
        for (id, title) in completed {
            crate::logging::log(format!(
                "skill session {title}: completion signal received; closing"
            ));
            if self.close_skill_session(id) {
                self.status.set_flash(FlashKind::Info(format!(
                    "✓ {} complete",
                    title.to_lowercase()
                )));
            }
        }
    }
}
