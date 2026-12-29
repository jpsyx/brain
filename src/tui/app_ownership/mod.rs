//! Keeps this TUI's launches and the machine's ownership record in agreement.

mod worker;

pub(crate) use worker::OwnershipWork;

use crate::tui::App;

impl App {
    /// One step, without waiting.
    pub(in crate::tui) fn tick_ownership(&mut self) {
        let now = self.services.monotonic_now();
        if self.services.ownership_work().poll_recovery() {
            self.services
                .ownership_work()
                .reap_before_starting(std::sync::Arc::clone(&self.context.command().workspace));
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
            .poll_maintenance(now, || launches.clone());
        if let Some(text) = told {
            self.status.set_error(text);
        }
    }

    /// Whether the receiver may start another job. A job that could not claim its
    /// conversation stays queued instead of failing.
    pub(in crate::tui) fn receiver_may_start(&self) -> bool {
        self.services.ownership_recovered() && self.services.ownership_is_usable()
    }
}
