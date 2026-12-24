//! Shared brain-panel tab observation and user navigation.

use crate::agent::AgentController;
use crate::tui::App;
use crate::tui::model::BrainTab;
use crate::tui::state::AdmissionPhase;

impl App {
    /// The tab actually showable right now: projected strictly from owned
    /// admissions, or `None` when no session tab is admitted.
    #[must_use]
    pub(crate) fn effective_brain_tab(&self) -> Option<BrainTab> {
        self.shell.active_brain_tab(&self.brain.projected_handles())
    }

    #[must_use]
    pub(crate) fn active_brain_phase(&self) -> Option<AdmissionPhase> {
        let tab = self.effective_brain_tab()?;
        self.brain.active_phase(tab)
    }

    pub(crate) fn active_brain_controller(&self) -> Option<&AgentController> {
        let tab = self.effective_brain_tab()?;
        self.brain.active_controller(tab)
    }

    pub(crate) fn active_brain_controller_mut(&mut self) -> Option<&mut AgentController> {
        let tab = self.effective_brain_tab()?;
        self.brain.active_controller_mut(tab)
    }

    pub(crate) fn active_brain_tab_title(&self) -> Option<&str> {
        let tab = self.effective_brain_tab()?;
        self.brain.active_tab_title(tab)
    }

    #[must_use]
    pub(crate) fn active_brain_tab_index(&self) -> Option<usize> {
        self.shell
            .active_brain_tab_index(&self.brain.projected_handles())
    }

    /// Pure layout-rect refresh (`brain_rect` only, zero controller access).
    /// Safe to call from receiver-reachable tab reconciliation paths.
    pub(crate) fn sync_panel_rect(&mut self) -> Option<ratatui::layout::Rect> {
        if !self.brain.any_panel_visible() {
            self.shell.record_brain_rect(None);
            return None;
        }
        let total = self.shell.terminal_area()?;
        let error_height = self.status.error().map_or(0, |message| {
            crate::tui::draw::error::error_banner_height(message, total)
        });
        let geom = crate::tui::draw::geometry::compute_shell_geometry(
            total,
            error_height,
            self.services.pending_task_changes() > 0,
            self.status.available_update().is_some(),
            true,
            self.shell.panel_side(),
            self.brain.tab_titles().len(),
        );
        self.shell.record_brain_rect(geom.brain_area);
        geom.brain_inner_term
    }

    /// Recompute shell layout from the last known terminal area, update
    /// `brain_rect`, and remeasure the visible active child PTY whenever its
    /// inner area is non-zero (suppressing zero-size PTY calls).
    pub(crate) fn sync_panel_geometry(&mut self) {
        if let Some(inner) = self.sync_panel_rect()
            && let Some(controller) = self.active_brain_controller_mut()
        {
            let _ = controller.resize(inner.height, inner.width);
        }
    }

    /// Record a terminal resize event, recompute panel geometry, and resize
    /// the visible child PTY when its inner dimensions are non-zero.
    pub(crate) fn handle_terminal_resize(&mut self, width: u16, height: u16) {
        self.shell
            .record_terminal_area(ratatui::layout::Rect::new(0, 0, width, height));
        self.sync_panel_geometry();
    }

    /// Select a showable brain-panel tab and focus the panel. A receiver-run
    /// insertion never calls this method.
    pub(crate) fn select_brain_tab(&mut self, tab: BrainTab) -> bool {
        let handles = self.brain.projected_handles();
        let selected = self.shell.select_brain_tab(tab, &handles);
        if selected {
            self.status.clear_alert();
            self.sync_panel_geometry();
        }
        selected
    }

    /// Select a 0-based slot in projected tab order (Main first when admitted,
    /// then non-Main tabs in ascending admission generation order).
    pub(crate) fn select_brain_tab_slot(&mut self, slot: usize) -> bool {
        let handles = self.brain.projected_handles();
        let selected = self.shell.select_brain_tab_slot(slot, &handles);
        if selected {
            self.status.clear_alert();
            self.sync_panel_geometry();
        }
        selected
    }

    pub(crate) fn cycle_brain_tab(&mut self, forward: bool) {
        let handles = self.brain.projected_handles();
        if self.shell.cycle_brain_tab(&handles, forward) {
            self.status.clear_alert();
            self.sync_panel_geometry();
        }
    }
}
