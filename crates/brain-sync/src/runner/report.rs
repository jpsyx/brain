//! What the runner writes to the `status` and `transfers` tables (plan unit
//! M4.2): when the phase changes at once, and otherwise at most once a
//! second. M4.3 reads these rows into the status model.
//!
//! | Key | Value |
//! | --- | --- |
//! | `phase` | `idle`, `capturing`, `publishing`, `discovering`, `applying`, `backoff`, `stopped` |
//! | `error`, `backoff_until` | While backing off: the failed step's error and when the retry is due, ms |
//! | `started` | When the runner took the lock, ms |
//! | `last_check`, `last_publish`, `last_apply` | When a discover cycle completed, a revision was published, a path was installed, ms |
//! | `exiting` | Set while the runner decides to exit (see `client::ensure_runner`) |

use std::time::{Duration, Instant};

use crate::engine::TransferProgress;
use crate::ledger::Board;

/// The longest the runner goes without writing a changed report.
const EVERY: Duration = Duration::from_secs(1);

/// What the runner is doing, as it reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Idle,
    Capturing,
    Publishing,
    Discovering,
    Applying,
    Backoff,
    Stopped,
}

impl Phase {
    const fn text(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Capturing => "capturing",
            Self::Publishing => "publishing",
            Self::Discovering => "discovering",
            Self::Applying => "applying",
            Self::Backoff => "backoff",
            Self::Stopped => "stopped",
        }
    }
}

/// What the phase is derived from.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Activity<'a> {
    pub backoff: bool,
    pub capturing: bool,
    pub discovering: bool,
    /// The last step did not settle.
    pub busy: bool,
    pub transfers: &'a [TransferProgress],
}

/// The phase `activity` shows: a backoff first, then capture, uploads, a
/// discover cycle, and downloads or other unsettled work.
pub(super) fn phase_of(activity: &Activity<'_>) -> Phase {
    let uploading = activity.transfers.iter().any(|transfer| transfer.upload);
    if activity.backoff {
        Phase::Backoff
    } else if activity.capturing {
        Phase::Capturing
    } else if uploading {
        Phase::Publishing
    } else if activity.discovering {
        Phase::Discovering
    } else if activity.busy || !activity.transfers.is_empty() {
        Phase::Applying
    } else {
        Phase::Idle
    }
}

/// The report the runner keeps and writes.
#[derive(Debug)]
pub(super) struct Reporter {
    phase: Phase,
    written_phase: Option<Phase>,
    written_at: Option<Instant>,
    /// Something besides the phase changed since the last write.
    changed: bool,
    error: Option<String>,
    backoff_until: Option<i64>,
    last_check: Option<i64>,
    last_publish: Option<i64>,
    last_apply: Option<i64>,
    transfers: Vec<TransferProgress>,
}

impl Reporter {
    pub const fn new() -> Self {
        Self {
            phase: Phase::Idle,
            written_phase: None,
            written_at: None,
            changed: false,
            error: None,
            backoff_until: None,
            last_check: None,
            last_publish: None,
            last_apply: None,
            transfers: Vec::new(),
        }
    }

    pub fn set_phase(&mut self, phase: Phase) {
        self.phase = phase;
    }

    /// A step failed: the error and when the retry is due.
    pub fn failed(&mut self, error: String, until_ms: Option<i64>) {
        self.error = Some(error);
        self.backoff_until = until_ms;
        self.changed = true;
    }

    /// A step succeeded: the backoff is over.
    pub fn recovered(&mut self) {
        if self.error.take().is_some() {
            self.backoff_until = None;
            self.changed = true;
        }
    }

    pub fn checked(&mut self, at: i64) {
        self.last_check = Some(at);
        self.changed = true;
    }

    pub fn published(&mut self, at: i64) {
        self.last_publish = Some(at);
        self.changed = true;
    }

    pub fn applied(&mut self, at: i64) {
        self.last_apply = Some(at);
        self.changed = true;
    }

    pub fn current_transfers(&self) -> &[TransferProgress] {
        &self.transfers
    }

    pub fn transfers(&mut self, transfers: Vec<TransferProgress>) {
        if transfers != self.transfers {
            self.transfers = transfers;
            self.changed = true;
        }
    }

    /// Writes the report when the phase changed, or when something else
    /// changed and the last write is a second old.
    pub fn flush(&mut self, board: &mut Board, now: Instant, at: i64) -> anyhow::Result<()> {
        let due = self
            .written_at
            .is_none_or(|written| now.duration_since(written) >= EVERY);
        if self.written_phase == Some(self.phase) && !(self.changed && due) {
            return Ok(());
        }
        let text = |value: Option<i64>| value.map(|ms| ms.to_string());
        board.report(
            &[
                ("phase", Some(self.phase.text().to_owned())),
                ("error", self.error.clone()),
                ("backoff_until", text(self.backoff_until)),
                ("last_check", text(self.last_check)),
                ("last_publish", text(self.last_publish)),
                ("last_apply", text(self.last_apply)),
            ],
            Some(&self.transfers),
            at,
        )?;
        self.written_phase = Some(self.phase);
        self.written_at = Some(now);
        self.changed = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transfer(upload: bool) -> TransferProgress {
        TransferProgress {
            upload,
            label: "a.md".to_owned(),
            bytes: 0,
            total: None,
        }
    }

    #[test]
    fn the_phase_names_the_most_telling_activity() {
        let up = [transfer(true)];
        let down = [transfer(false)];
        let phase = |activity: Activity<'_>| phase_of(&activity);
        assert_eq!(phase(Activity::default()), Phase::Idle);
        assert_eq!(
            phase(Activity {
                backoff: true,
                capturing: true,
                ..Activity::default()
            }),
            Phase::Backoff
        );
        assert_eq!(
            phase(Activity {
                capturing: true,
                transfers: &up,
                ..Activity::default()
            }),
            Phase::Capturing
        );
        assert_eq!(
            phase(Activity {
                discovering: true,
                transfers: &up,
                ..Activity::default()
            }),
            Phase::Publishing
        );
        assert_eq!(
            phase(Activity {
                discovering: true,
                transfers: &down,
                ..Activity::default()
            }),
            Phase::Discovering
        );
        assert_eq!(
            phase(Activity {
                transfers: &down,
                ..Activity::default()
            }),
            Phase::Applying
        );
        assert_eq!(
            phase(Activity {
                busy: true,
                ..Activity::default()
            }),
            Phase::Applying
        );
    }
}
