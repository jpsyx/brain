//! A claimed job that waits because this TUI may not start an agent yet.
//!
//! While the ownership record is lost, the run stays: its cleanup needs the
//! record. While only the server is gone, the job goes back to the queue,
//! because a preparation may take two minutes and an outage has no limit.

use crate::tui::App;
use crate::tui::receiver::{ClaimedReceiverRun, DurableReceiverRun};

impl App {
    /// Give a job whose agent has not started back when the server is gone. It
    /// is prepared again when the server is back.
    pub(super) fn release_receiver_run_without_server(&mut self) {
        if self.receiver.server_registered() || !self.services.ownership_is_usable() {
            return;
        }
        let run = self.receiver.take_durable_run();
        if unstarted_claim(&run).is_some_and(|claimed| self.release_receiver_launch(claimed)) {
            super::diag::note("dispatch", "server-gone");
            self.discard_unstarted_receiver_run(run);
        } else {
            self.receiver.store_durable_run(run);
        }
    }

    /// Whether the job went back to the queue. After the launch deadline it does
    /// not. Without a hold that deadline comes no later than the end of the
    /// preparation budget, so a preparation that is too slow costs an attempt.
    pub(super) fn release_receiver_launch(&self, claimed: &ClaimedReceiverRun) -> bool {
        self.services
            .release_receiver_launch(
                claimed.claim.job().id(),
                claimed.claim.claim().owner(),
                self.receiver_now_unix_ms(),
            )
            .unwrap_or_else(|error| {
                super::diag::failed("dispatch-release", error.as_ref());
                false
            })
    }

    /// Renew the claim and the launch deadline of a run that waits. Returns
    /// `false` when the claim is gone. A store error leaves that open.
    pub(super) fn hold_receiver_launch(&self, claimed: &ClaimedReceiverRun) -> bool {
        let now = self.receiver_now_unix_ms();
        self.services
            .hold_receiver_launch(
                claimed.claim.job().id(),
                claimed.claim.claim().owner(),
                now,
                now.saturating_add(super::dispatch::CLAIM_LIFETIME_MS),
            )
            .unwrap_or_else(|error| {
                super::diag::failed("dispatch-hold", error.as_ref());
                true
            })
    }

    fn discard_unstarted_receiver_run(&mut self, run: DurableReceiverRun) {
        let (claimed, handle) = match run {
            DurableReceiverRun::Claimed(claimed) | DurableReceiverRun::RecoveryClaimed(claimed) => {
                (claimed, None)
            }
            DurableReceiverRun::Probing(probe) => {
                probe.pending.cancel();
                (probe.claimed, Some(probe.handle))
            }
            DurableReceiverRun::RecoveryProbing(probe) => {
                probe.pending.cancel();
                (probe.claimed, Some(probe.handle))
            }
            DurableReceiverRun::Preparing(prep) => {
                prep.pending.cancel();
                let _ = self.services.release_receiver_session(&prep.attribution);
                (prep.claimed, Some(prep.handle))
            }
            DurableReceiverRun::RecoveryPreparing(prep) => {
                prep.pending.cancel();
                let _ = self.services.release_receiver_session(&prep.attribution);
                (prep.claimed, Some(prep.handle))
            }
            other => {
                self.receiver.store_durable_run(other);
                return;
            }
        };
        if let Some(handle) = handle {
            self.retire_unattached_receiver_admission(handle);
        }
        self.services
            .cancel_receiver_attachment_stage(claimed.claim.job().id());
        let _ = self.cleanup_receiver_instance_files_checked(claimed.identity.instance());
    }
}

/// The claim of a run whose agent has certainly not started.
const fn unstarted_claim(run: &DurableReceiverRun) -> Option<&ClaimedReceiverRun> {
    match run {
        DurableReceiverRun::Claimed(claimed) | DurableReceiverRun::RecoveryClaimed(claimed) => {
            Some(claimed)
        }
        DurableReceiverRun::Probing(probe) => Some(&probe.claimed),
        DurableReceiverRun::RecoveryProbing(probe) => Some(&probe.claimed),
        DurableReceiverRun::Preparing(prep) => Some(&prep.claimed),
        DurableReceiverRun::RecoveryPreparing(prep) => Some(&prep.claimed),
        _ => None,
    }
}
