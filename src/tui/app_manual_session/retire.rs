//! Target-specific Main retirement: closes Main into a process-owned
//! reservation (retaining its exact native lock until TUI quit) or into
//! `ClosedUnbound` if closed before an accepted binding existed.

use crate::manual_session::ManualSessionRole;
use crate::state::MainReservation;
use crate::tui::App;
use crate::tui::model::{BrainTab, SessionHandle};
use crate::tui::state::{PendingLaunchTarget, RetainedFailedController};

use super::history::MainHistoryState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::tui) enum MainRetireReason {
    #[allow(dead_code)] // Wired into Ctrl+X and Close picker in Task 19.
    ExplicitClose,
    NormalExit,
    Refused,
    StartupFailed,
    RetryFresh,
}

struct MainReopen {
    navigation_revision: u64,
    prompt: Option<String>,
}

pub(in crate::tui) struct MainRetirement {
    reason: MainRetireReason,
    pub(in crate::tui) ownership_nonce: Option<String>,
    replacing: Option<SessionHandle>,
    reopen: Option<MainReopen>,
}

impl MainRetirement {
    pub(in crate::tui) fn new(reason: MainRetireReason, ownership_nonce: Option<String>) -> Self {
        Self {
            reason,
            ownership_nonce,
            replacing: None,
            reopen: None,
        }
    }

    pub(in crate::tui) fn cancel_reopen(&mut self) {
        self.reopen = None;
    }

    pub(super) fn confirm_stopped_launch(&mut self, nonce: Option<String>) {
        if self.replacing.is_some() && self.ownership_nonce != nonce {
            self.cancel_reopen();
            self.ownership_nonce = nonce;
        }
    }
}

impl App {
    /// An exact hook can rotate the native ID before the UI adopts a reopen.
    /// Preserve the prior reservation on stale evidence or a changed lock.
    pub(super) fn reconcile_reopened_main(
        &mut self,
        original: &MainReservation,
        stopped_nonce: Option<&str>,
        bound: Option<&crate::agent::AgentSession>,
        handle: crate::tui::model::SessionHandle,
    ) -> anyhow::Result<()> {
        if !matches!(self.brain.main_history(), MainHistoryState::Reserved(current) if current == original)
            || self
                .brain
                .admissions()
                .handle_for_tab(BrainTab::Main)
                .is_some_and(|current| current != handle)
            || (bound.is_none() && stopped_nonce.is_none())
        {
            return Ok(());
        }
        let mut reservation = original.clone();
        if let Some(session) = bound {
            reservation.record.agent_session.clone_from(session);
        }
        if self.services.reuse_reserved_main(&reservation)? {
            reservation.ownership_nonce = stopped_nonce.map(str::to_owned);
            reservation.retired_generation = handle.generation;
            self.brain
                .set_main_history(MainHistoryState::Reserved(reservation));
        }
        Ok(())
    }

    pub(in crate::tui) fn release_reserved_main_claim(&self) {
        if let MainHistoryState::Reserved(reservation) = self.brain.main_history() {
            self.defer_main_claim_release(reservation.ownership_nonce.as_deref());
        }
    }

    fn defer_main_claim_release(&self, nonce: Option<&str>) {
        if let (Some(ownership), Some(nonce)) = (self.context.ownership(), nonce) {
            ownership.defer_reserved_main_release(nonce);
        }
    }

    /// Explicitly close Main (from `Ctrl+X` or palette Close) into a
    /// process-owned reservation until TUI quit.
    #[allow(dead_code)] // Wired into Ctrl+X and Close picker in Task 19.
    pub(crate) fn close_main_session(&mut self) -> bool {
        self.retire_main_session(MainRetireReason::ExplicitClose)
    }

    /// Retire Main according to `reason`. Returns `true` when Main's live
    /// controller/pending launch has settled cleanly; returns `false` if
    /// shutdown failed and Main remains in a retryable closing state.
    pub(in crate::tui) fn retire_main_session(&mut self, reason: MainRetireReason) -> bool {
        self.retire_or_reopen_main(reason, None)
    }

    pub(in crate::tui) fn reopen_exited_main(&mut self, prompt: Option<&str>) -> bool {
        let navigation_revision = self.shell.navigation_revision();
        let request = MainReopen {
            navigation_revision,
            prompt: prompt.map(str::to_owned),
        };
        self.retire_or_reopen_main(MainRetireReason::StartupFailed, Some(request))
    }

    fn retire_or_reopen_main(
        &mut self,
        reason: MainRetireReason,
        reopen: Option<MainReopen>,
    ) -> bool {
        let old_handles = self.brain.projected_handles();
        let main_handle = self.brain.admissions().handle_for_tab(BrainTab::Main);
        let mut retirement = MainRetirement::new(
            reason,
            self.brain
                .main_controller()
                .and_then(crate::agent::AgentController::watched_launch)
                .map(|launch| launch.nonce),
        );

        // Always cancel any in-flight pending preparation for Main first so a
        // late worker outcome is fenced out, and discard any unsent queued requests.
        self.brain.cancel_pending_target(&PendingLaunchTarget::Main);
        let discarded = self.brain.discard_main_requests();
        if discarded > 0 {
            crate::logging::log(format!(
                "main retirement discarded unsent requests count={discarded}"
            ));
            self.status
                .set_flash(crate::tui::modal_state::FlashKind::Info(format!(
                    "Discarded {discarded} unsent request{}.",
                    if discarded == 1 { "" } else { "s" }
                )));
        }

        let scope = self.manual_session_scope();

        if main_handle.is_some_and(|handle| {
            self.brain
                .closing_manual_spawn(&PendingLaunchTarget::Main, handle)
        }) || self.brain.has_retained_failed(&PendingLaunchTarget::Main)
        {
            return false;
        }

        // If Main's controller already stopped cleanly earlier and only DB
        // finalization is still pending, perform an idempotent retry of
        // `finalize_main_retirement` instead of falling into the pre-controller
        // branch (which would delete the Closing guard while leaving stale
        // `deferred_main_retire` armed).
        if self.brain.has_deferred_main_retire()
            && let Some(deferred_reason) = self.brain.take_deferred_main_retire()
        {
            return self.finalize_main_retirement(deferred_reason, &old_handles);
        }

        if self.brain.main_controller().is_none() {
            // Pending / starting Main closed before a live controller attached.
            if let Some(handle) = main_handle {
                self.brain.admissions_mut().remove(handle);
            }
            self.brain.clear_session();
            self.brain.disarm_resume_arrival();
            if matches!(
                reason,
                MainRetireReason::ExplicitClose
                    | MainRetireReason::NormalExit
                    | MainRetireReason::Refused
            ) && let Ok(rows) = self.services.manual_sessions(&scope)
            {
                let has_saved_main = rows
                    .iter()
                    .any(|row| row.id == *self.brain.main_manual_session_id());
                if !has_saved_main
                    && matches!(self.brain.main_history(), MainHistoryState::FirstAdoption)
                {
                    self.brain.set_main_history(MainHistoryState::ClosedUnbound);
                }
            }
            self.reconcile_brain_after_change(&old_handles);
            return true;
        }

        // Mark Main as Closing immediately so sends and new focus are blocked
        // while shutdown runs.
        if let Some(handle) = main_handle {
            let _ = self.brain.admissions_mut().mark_closing(handle);
        }

        if let Some(controller) = self.brain.main_controller_mut() {
            let stopped = controller.shutdown_interactive();
            if stopped != Ok(true) || controller.has_pending_cleanup() {
                let exit_to_report = stopped == Ok(false)
                    && reason == MainRetireReason::StartupFailed
                    && reopen.is_none();
                let mut accepted = false;
                if let Some(failed_controller) = self.brain.take_main_controller_only() {
                    if stopped == Ok(false)
                        && retirement.ownership_nonce.is_some()
                        && main_handle.is_some()
                        && reopen.is_some()
                    {
                        retirement.replacing = main_handle;
                        retirement.reopen = reopen;
                        accepted = true;
                    }
                    self.brain.disarm_resume_arrival();
                    self.brain.set_deferred_main_retire(retirement);
                    self.brain
                        .retain_failed_controller(RetainedFailedController {
                            target: PendingLaunchTarget::Main,
                            controller: failed_controller,
                            manual_cleanup: None,
                            skill_cleanup: None,
                        });
                }
                if let Err(error) = stopped {
                    self.report_manual_launch_error(&error.into());
                } else if exit_to_report {
                    // The later cleanup completion says nothing, so say it now.
                    self.report_main_startup_exit();
                }
                return accepted;
            }
        }

        // Controller stopped cleanly with no pending cleanup: detach it and
        // disarm startup refusal tracking BEFORE running SQLite finalization so
        // Stage 1 of the next tick (`close_exited_brain_panel`) cannot observe
        // the stopped controller and reclassify `ExplicitClose` into
        // `StartupFailed`, and `shutdown_controllers()` cannot shut it down twice.
        let _ = self.brain.take_main_controller_only();
        self.brain.disarm_resume_arrival();

        self.finalize_main_retirement(retirement, &old_handles)
            && reopen
                .is_none_or(|request| self.start_requested_main(request.prompt.as_deref(), true))
    }

    pub(in crate::tui) fn finalize_main_retirement(
        &mut self,
        mut retirement: MainRetirement,
        old_handles: &[crate::tui::model::SessionHandle],
    ) -> bool {
        let reason = retirement.reason;
        let scope = self.manual_session_scope();
        let pid = i32::try_from(std::process::id()).unwrap_or(0);
        let main_handle = self.brain.admissions().handle_for_tab(BrainTab::Main);
        if let Some(original) = retirement.replacing
            && (main_handle != Some(original)
                || !self.brain.is_main_closing()
                || self.brain.main_controller().is_some())
        {
            self.defer_main_claim_release(retirement.ownership_nonce.as_deref());
            return true;
        }
        // A store error retries cleanup alone. The original request is spent.
        let reopen = retirement.reopen.take();

        // Reconcile the winning native session binding (including any hook
        // rotation that occurred while Main was alive), propagating SQLite
        // errors instead of silently treating them as unbound.
        let locked_native = match self
            .services
            .locked_session_for_instance_checked(self.brain.instance(), &scope)
        {
            Ok(session_id) => session_id,
            Err(error) => {
                crate::logging::log(format!(
                    "main retirement locked_session_for_instance lookup failed (keeping Closing for retry): {error:#}"
                ));
                self.brain.set_deferred_main_retire(retirement);
                return false;
            }
        };
        if let Some(ref session_id) = locked_native {
            self.brain
                .record_interactive_agent_session(session_id.clone());
        }
        let saved_main_res = self.services.manual_sessions(&scope).map(|rows| {
            rows.into_iter().find(|row| {
                row.role == ManualSessionRole::Main
                    && row.id == *self.brain.main_manual_session_id()
            })
        });

        let retired_generation = main_handle.map_or(0, |h| h.generation);

        match reason {
            MainRetireReason::ExplicitClose
            | MainRetireReason::NormalExit
            | MainRetireReason::Refused => {
                match saved_main_res {
                    Ok(Some(mut record)) if locked_native.is_some() => {
                        if let Some(native_id) = locked_native
                            && let Ok(session) = crate::agent::AgentSession::new(&native_id)
                        {
                            record.agent_session = session;
                        }
                        // Retain `locked_pid` and mapping in DB until TUI quit!
                        let mut reservation =
                            MainReservation::new(record, scope, pid, retired_generation);
                        reservation
                            .ownership_nonce
                            .clone_from(&retirement.ownership_nonce);
                        self.brain
                            .set_main_history(MainHistoryState::Reserved(reservation));
                    }
                    Ok(_) => {
                        if matches!(self.brain.main_history(), MainHistoryState::FirstAdoption) {
                            self.brain.set_main_history(MainHistoryState::ClosedUnbound);
                        }
                    }
                    Err(error) => {
                        // Keep Main in Closing admission so retirement remains
                        // cleanly retryable instead of losing the reservation or lock.
                        crate::logging::log(format!(
                            "main retirement manual_sessions lookup failed (keeping Closing for retry): {error:#}"
                        ));
                        self.brain.set_deferred_main_retire(retirement);
                        return false;
                    }
                }
            }
            MainRetireReason::StartupFailed | MainRetireReason::RetryFresh => {
                if let Err(error) = self
                    .services
                    .release_manual_session(self.brain.main_manual_session_id(), &scope)
                {
                    crate::logging::log(format!(
                        "main session release failed (keeping Closing for retry): {error:#}"
                    ));
                    self.brain.set_deferred_main_retire(retirement);
                    return false;
                }
                if matches!(self.brain.main_history(), MainHistoryState::Reserved(_)) {
                    self.brain.set_main_history(MainHistoryState::FirstAdoption);
                }
            }
        }

        if reason == MainRetireReason::Refused {
            let _ = self.brain.take_main_controller_only();
            self.brain.clear_session();
            self.brain.disarm_resume_arrival();
            if let Some(handle) = main_handle {
                self.brain.admissions_mut().mark_stopped(handle);
            }
            return true;
        }
        self.brain.take_main();
        if let Some(handle) = main_handle {
            self.brain.admissions_mut().remove(handle);
        }
        self.brain.clear_session();
        self.brain.disarm_resume_arrival();
        self.reconcile_brain_after_change(old_handles);
        self.reload_after_brain();
        if !matches!(self.brain.main_history(), MainHistoryState::Reserved(_)) {
            self.defer_main_claim_release(retirement.ownership_nonce.as_deref());
        }
        if let Some(request) = reopen {
            let select = request.navigation_revision == self.shell.navigation_revision();
            self.start_requested_main(request.prompt.as_deref(), select);
        }
        true
    }
}
