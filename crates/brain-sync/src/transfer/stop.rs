//! The stop of a job whose poll failed: it is told to stop and polled until
//! it ends, keeping its slot meanwhile, so it can never land after the work
//! that replaces it (final review B8).

use std::time::Instant;

use super::{Slot, Transfers};
use crate::remote::{JobState, Remote, RemoteError};

/// How far the stop of a job whose poll failed has gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stopping {
    /// The remote has not taken the stop yet: ask again.
    Unsent,
    /// The remote took it. rclone ends the job only when it notices, and
    /// the upload may land meanwhile: poll until it ends.
    Sent,
}

impl Transfers {
    /// Moves on the stop of each job whose poll failed, when it is due: asks
    /// again for a stop the remote has not taken, or polls a job told to stop
    /// until it ends. Never the step's error: the failed poll was.
    pub fn stop_failed(&mut self, remote: &dyn Remote) {
        let now = Instant::now();
        let due: Vec<Slot> = self
            .running
            .iter()
            .filter(|(_, running)| {
                running.stopping.is_some() && (self.unpaced || now >= running.next_poll)
            })
            .map(|(slot, _)| *slot)
            .collect();
        for slot in due {
            self.stop(remote, slot, now);
        }
    }

    /// Tells the job in `slot` to stop, unless the remote took that already,
    /// then polls it. Its slot is free once it has ended, or once the remote
    /// does not know it; until then it is held.
    pub(super) fn stop(&mut self, remote: &dyn Remote, slot: Slot, now: Instant) {
        let sink = std::sync::Arc::clone(&self.log);
        let Some(running) = self.running.get_mut(&slot) else {
            return;
        };
        if running.stopping != Some(Stopping::Sent) {
            match remote.cancel(running.job) {
                Ok(()) => {
                    crate::log::log_line(
                        &sink,
                        &format!("brain-sync transfer: told {} to stop", running.label),
                    );
                    running.stopping = Some(Stopping::Sent);
                }
                Err(RemoteError::NotFound(_)) => {
                    crate::log::log_line(
                        &sink,
                        &format!(
                            "brain-sync transfer: {} is already gone from the remote; freeing its slot",
                            running.label
                        ),
                    );
                    self.running.remove(&slot);
                    return;
                }
                Err(error) => {
                    crate::log::log_line(
                        &sink,
                        &format!(
                            "brain-sync transfer: telling {} to stop failed: {error}; asking again later",
                            running.label
                        ),
                    );
                    running.stopping = Some(Stopping::Unsent);
                    running.pace(slot, now);
                    return;
                }
            }
        }
        // A job that ends `Done` landed before its slot is free, so before
        // the work that replaces it starts.
        let ended = matches!(
            remote.job(running.job),
            Ok(JobState::Done | JobState::Failed(_))
                | Err(RemoteError::Immutable(_) | RemoteError::NotFound(_))
        );
        if ended {
            crate::log::log_line(
                &sink,
                &format!(
                    "brain-sync transfer: {} ended after its stop; freeing its slot",
                    running.label
                ),
            );
            self.running.remove(&slot);
        } else {
            running.pace(slot, now);
        }
    }
}
