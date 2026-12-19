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

    /// Select a showable brain-panel tab and focus the panel. A receiver-run
    /// insertion never calls this method.
    pub(crate) fn select_brain_tab(&mut self, tab: BrainTab) -> bool {
        let handles = self.brain.projected_handles();
        let selected = self.shell.select_brain_tab(tab, &handles);
        if selected {
            self.status.clear_alert();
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
        }
        selected
    }

    pub(crate) fn cycle_brain_tab(&mut self, forward: bool) {
        let handles = self.brain.projected_handles();
        if self.shell.cycle_brain_tab(&handles, forward) {
            self.status.clear_alert();
        }
    }
}
