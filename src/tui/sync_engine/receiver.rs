//! The receiver's side of a v2 workspace (plan unit M5.7, design 4.10
//! receiver row and 4.12): a claimed run asks the runner for one remote
//! check and starts once it lands or three seconds pass, and
//! a finished answer asks for a publish. Neither ever waits on a sync.

use brain_sync::client::{RequestArgs, RequestKind};

use crate::state::ReceiverJobId;
use crate::tui::App;
use crate::tui::receiver::{
    EngineFreshness, EngineFreshnessRequest, ReceiverEffectOutcome, engine_freshness,
};

impl App {
    /// Freshness for claimed run `job`: the first call asks for a remote
    /// check and notes the status's last check; later calls complete once
    /// that check advanced with nothing applying, or after three seconds. A
    /// request that cannot be recorded completes at once. Logs one line and
    /// shows no flash.
    pub(crate) fn execute_engine_freshness_effect(
        &mut self,
        job: ReceiverJobId,
    ) -> ReceiverEffectOutcome {
        let workspace = std::sync::Arc::clone(&self.context.command().workspace);
        let now = self.services.monotonic_now();
        let Some(request) = self.receiver.engine_freshness_request(job) else {
            let seen_check_ms = self
                .services
                .sync_engine_status(&workspace)
                .inspect_err(|error| {
                    crate::logging::log(format!(
                        "receiver freshness job={job}: reading the sync status failed: {error:#}; treating the last check as unknown"
                    ));
                })
                .ok()
                .and_then(|status| status.last_check_ms);
            if let Err(error) = self.services.submit_sync(
                &workspace,
                RequestKind::Discover,
                &RequestArgs::default(),
            ) {
                crate::logging::log(format!(
                    "receiver freshness job={job}: the remote check could not be requested ({error:#}); starting on local state"
                ));
                return ReceiverEffectOutcome::Completed;
            }
            self.receiver
                .note_engine_freshness_request(EngineFreshnessRequest {
                    job,
                    requested_at: now,
                    seen_check_ms,
                });
            return ReceiverEffectOutcome::FreshnessPending;
        };
        let status = match self.services.sync_engine_status(&workspace) {
            Ok(status) => {
                super::note_polled_ok("receiver freshness status");
                Some(status)
            }
            Err(error) => {
                super::log_polled_error(
                    "receiver freshness status",
                    &format!("reading the sync status failed: {error:#}"),
                );
                None
            }
        };
        let waited = now.duration_since(request.requested_at).as_millis();
        let line = match engine_freshness(
            request.requested_at,
            now,
            request.seen_check_ms,
            status.as_ref(),
        ) {
            EngineFreshness::Waiting => return ReceiverEffectOutcome::FreshnessPending,
            EngineFreshness::Checked => {
                format!("receiver freshness job={job}: the remote check landed after {waited} ms")
            }
            EngineFreshness::LimitReached => format!(
                "receiver freshness job={job}: no remote check after {waited} ms; starting on local state"
            ),
        };
        self.receiver.clear_engine_freshness_request();
        crate::logging::log(line);
        ReceiverEffectOutcome::Completed
    }

    /// After an answer: ask the runner to publish what the agent wrote. A
    /// failure is logged; the runner's own capture still finds the changes.
    pub(crate) fn publish_after_receiver_answer(&self, job: ReceiverJobId) {
        let workspace = self.context.workspace();
        match self
            .services
            .submit_sync(workspace, RequestKind::Publish, &RequestArgs::default())
        {
            Ok(()) => crate::logging::log(format!("receiver answer job={job}: publish requested")),
            Err(error) => crate::logging::log(format!(
                "receiver answer job={job}: the publish could not be requested ({error:#}); the runner's next capture finds the changes"
            )),
        }
    }
}
