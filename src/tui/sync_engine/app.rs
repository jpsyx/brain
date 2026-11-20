//! The app's v2 sync actions (plan unit M5.4): start, stop, the footer,
//! "Sync brain now", the status modal and the conflict review.

use brain_sync::client::{RequestArgs, RequestKind};

use super::STATUS_POLL;
use super::view::{footer, reload_due, status_lines};
use crate::sync::v2::command::conflicts::select::Choice;
use crate::sync::v2::command::conflicts::view::{label, short};
use crate::tui::App;
use crate::tui::modal_state::FlashKind;
use crate::tui::overlay::{Overlay, close_overlay, open_overlay};
use crate::tui::state::TriageGateBasis;
use crate::tui::sync_conflicts::ConflictReview;

impl App {
    /// Startup for a v2 workspace: hold the runner open, ask for one remote
    /// check, and defer the daily-triage nudge until that check lands or five
    /// seconds pass. Starts no legacy watcher, puller or pull.
    pub(crate) fn start_sync_engine(&mut self) {
        self.services.bind_sync_engine();
        let workspace = std::sync::Arc::clone(&self.context.command().workspace);
        if let Err(error) = self.services.hold_sync_lease(&workspace) {
            crate::logging::log(format!("sync v2: frontend lease failed: {error:#}"));
        }
        if let Err(error) =
            self.services
                .submit_sync(&workspace, RequestKind::Discover, &RequestArgs::default())
        {
            crate::logging::log(format!("sync v2: startup discover failed: {error:#}"));
        }
        let armed_at = self.services.monotonic_now();
        let armed_ms = self.services.utc_now().timestamp_millis();
        self.status
            .arm_triage_gate_on(TriageGateBasis::Engine { armed_ms, armed_at }, armed_at);
    }

    /// Shutdown for a v2 workspace: drop the lease. Starts nothing and waits
    /// for nothing; the runner exits on its own once idle.
    pub(crate) fn release_sync_lease(&mut self) {
        if self.services.release_sync_lease() {
            crate::logging::log("sync v2: frontend lease released");
        }
    }

    /// The footer and the task reload, from a status read at most every
    /// [`STATUS_POLL`].
    pub(crate) fn tick_sync_engine_status(&mut self) {
        let now = self.services.monotonic_now();
        if !self.status.sync_poll_due(now) {
            return;
        }
        self.status.schedule_next_sync_poll_in(now, STATUS_POLL);
        let Ok(status) = self.services.sync_engine_status(self.context.workspace()) else {
            self.status.set_sync_status(None);
            return;
        };
        let shown = footer(&status, self.services.utc_now().timestamp_millis());
        self.status.set_sync_status(shown.activity);
        self.status.set_sync_warning(shown.warning);
        let due = reload_due(
            self.status.last_seen_apply_generation(),
            status.apply_generation,
        );
        self.status.record_apply_generation(status.apply_generation);
        if due && let Err(error) = self.reload_tasks() {
            crate::logging::log(format!("post-sync task refresh failed: {error:#}"));
            self.status.set_flash(FlashKind::Error(format!(
                "post-sync task refresh failed: {error}"
            )));
        }
    }

    /// "Sync brain now" for a v2 workspace: one `Sync` request.
    pub(crate) fn sync_engine_now(&mut self) {
        match self.services.submit_sync(
            self.context.workspace(),
            RequestKind::Sync,
            &RequestArgs::default(),
        ) {
            Ok(()) => {
                crate::logging::log("palette requested a v2 sync");
                self.status
                    .set_flash(FlashKind::Info("✓ sync requested".to_owned()));
            }
            Err(error) => {
                crate::logging::log(format!("sync v2: palette sync failed: {error:#}"));
                self.status
                    .set_flash(FlashKind::Error(format!("sync could not start: {error}")));
            }
        }
    }

    /// The "Show sync status" modal's body for a v2 workspace.
    #[must_use]
    pub(crate) fn sync_engine_status_lines(&self) -> Vec<String> {
        let workspace = self.context.workspace();
        match self.services.sync_engine_status(workspace) {
            Ok(status) => status_lines(
                workspace.name().as_str(),
                &status,
                self.services.utc_now().timestamp_millis(),
            ),
            Err(error) => vec![format!("The sync status could not be read: {error:#}")],
        }
    }

    /// "Review sync conflicts": the captive conflict overlay on v2, a pointer
    /// to the legacy command otherwise.
    pub(crate) fn open_sync_conflicts(&mut self) {
        let workspace = self.context.workspace();
        let name = workspace.name().as_str().to_owned();
        if !self.services.sync_engine_bound() {
            self.status.set_flash(FlashKind::Info(format!(
                "this workspace syncs with the legacy engine; review its conflicts with `brain sync resolve -w {name}`"
            )));
            return;
        }
        match self.services.sync_conflicts(workspace) {
            Ok(list) => {
                crate::logging::log(format!(
                    "palette review sync conflicts count={}",
                    list.conflicts.len()
                ));
                open_overlay(
                    &mut self.overlay,
                    Overlay::SyncConflicts(ConflictReview::new(name, list)),
                );
            }
            Err(error) => self.status.set_flash(FlashKind::Error(format!(
                "sync conflicts could not be read: {error}"
            ))),
        }
    }

    /// Asks the runner for `choice`, then for a sync that writes and
    /// publishes it, the same requests `brain sync restore` and
    /// `brain sync conflicts --dismiss` make. Never waits for them.
    pub(crate) fn choose_sync_conflict(&mut self, choice: &Choice) {
        let workspace = std::sync::Arc::clone(&self.context.command().workspace);
        let (kind, args) = choice.request();
        let what = label(choice.target());
        let submitted = self
            .services
            .submit_sync(&workspace, kind, &args)
            .and_then(|()| {
                self.services
                    .submit_sync(&workspace, RequestKind::Sync, &RequestArgs::default())
            });
        if let Err(error) = submitted {
            crate::logging::log(format!("sync v2: {} failed: {error:#}", kind.as_str()));
            self.status.set_flash(FlashKind::Error(format!(
                "could not {} {what}: {error}",
                kind.as_str()
            )));
            return;
        }
        crate::logging::log(format!("sync v2: requested {} of {what}", kind.as_str()));
        let done = match choice {
            Choice::Restore(_, revision) => {
                format!("✓ restoring {what} to version {}", short(*revision))
            }
            Choice::Dismiss(_) => format!("✓ keeping the current version of {what}"),
        };
        self.status.set_flash(FlashKind::Info(done));
        let left = match self.overlay.as_mut() {
            Some(Overlay::SyncConflicts(review)) => review.resolved(choice.target()),
            _ => return,
        };
        if left == 0 {
            close_overlay(&mut self.overlay);
        }
    }
}
