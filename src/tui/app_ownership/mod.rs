//! Keeps this TUI's launches and the machine's ownership record in agreement.

mod clear;
mod refusal;
mod status;
mod stop;
#[cfg(test)]
pub(in crate::tui) mod test_support;
mod worker;
pub(in crate::tui) use worker::{in_background, reap_workspace_locks};

pub(crate) use clear::ClearStep;
pub(crate) use worker::OwnershipWork;

use crate::tui::App;

impl App {
    /// One step, without waiting.
    pub(in crate::tui) fn tick_ownership(&mut self) {
        let now = self.services.monotonic_now();
        let workspace = &self.context.command().workspace;
        if self.services.ownership_work().poll_recovery() {
            self.services
                .ownership_work()
                .reap_before_starting(std::sync::Arc::clone(workspace));
        }
        let launches: Vec<_> = self
            .brain
            .watched_launches()
            .into_iter()
            .map(|(_, launch)| launch)
            .collect();
        let told = self
            .services
            .ownership_work()
            .poll_maintenance(workspace, now, || launches.clone());
        if let Some(text) = told {
            self.status.set_error(text);
        }
        let watched: Vec<_> = self
            .brain
            .watched_launches()
            .into_iter()
            .filter_map(|(tab, launch)| {
                self.brain
                    .admissions()
                    .handle_for_tab(tab)
                    .map(|handle| (handle, launch))
            })
            .collect();
        for stop in self
            .services
            .ownership_work()
            .poll_refusals(workspace, &watched)
        {
            self.stop_refused_launch(&stop);
        }
        self.finish_refused_stops();
        if let Some(step) = self.services.ownership_work().poll_clearing() {
            self.show_clear_step(step);
        }
        if let Some(result) = self.services.ownership_work().poll_receiver_status() {
            self.show_receiver_status_result(result);
        }
    }

    /// Whether the receiver may start another job. A job that could not claim its
    /// conversation stays queued instead of failing, and so does one that comes
    /// while the server does not have this TUI.
    pub(in crate::tui) fn receiver_may_start(&self) -> bool {
        self.services.ownership_recovered()
            && self.services.ownership_is_usable()
            && self.receiver.server_registered()
    }
}
