//! What the runner writes to the `status` and `transfers` tables (plan unit
//! M4.2): when the phase changes at once, and otherwise at most once a
//! second. `ledger::status` reads these rows into the status model (M4.3).
//!
//! | Key | Value |
//! | --- | --- |
//! | `phase` | `idle`, `capturing`, `publishing`, `discovering`, `applying`, `backoff`, `stopped` |
//! | `error`, `backoff_until` | While backing off: the failed step's error and when the retry is due, ms |
//! | `started` | When the runner took the lock, ms |
//! | `last_check`, `last_publish`, `last_apply` | When a discover cycle completed, a revision was published, a path was installed, ms |
//! | `conflicts`, `apply_generation` | Written at the end of each pass (see `summary`) |
//! | `exiting` | Set while the runner decides to exit (see `client::ensure_runner`) |

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::engine::TransferProgress;
use crate::ledger::status::{key, number};
use crate::ledger::{Board, Phase};

/// The longest the runner goes without writing a changed report.
pub(super) const EVERY: Duration = Duration::from_secs(1);

/// What the phase is derived from.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Activity<'a> {
    /// The failed step's retry time and error, while backing off.
    pub backoff: Option<(i64, &'a str)>,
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
    if let Some((until_ms, error)) = activity.backoff {
        Phase::Backoff {
            until_ms,
            error: error.to_owned(),
        }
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
    /// `last_check` moved and must flush right away so a waiting receiver
    /// freshness check sees it without waiting for `EVERY`.
    urgent: bool,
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
            urgent: false,
            error: None,
            backoff_until: None,
            last_check: None,
            last_publish: None,
            last_apply: None,
            transfers: Vec::new(),
        }
    }

    /// Keeps the times an earlier runner recorded, so a runner that has not
    /// checked yet does not erase the last check.
    pub fn resume(&mut self, stored: &BTreeMap<String, String>) {
        self.last_check = number(stored, key::LAST_CHECK);
        self.last_publish = number(stored, key::LAST_PUBLISH);
        self.last_apply = number(stored, key::LAST_APPLY);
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
        self.urgent = true;
    }

    pub fn published(&mut self, at: i64) {
        self.last_publish = Some(at);
        self.changed = true;
    }

    pub fn applied(&mut self, at: i64) {
        self.last_apply = Some(at);
        self.changed = true;
    }

    /// The retry time and error while backing off.
    pub fn backoff(&self) -> Option<(i64, &str)> {
        self.error
            .as_deref()
            .map(|error| (self.backoff_until.unwrap_or_default(), error))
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
        if self.written_phase.as_ref() == Some(&self.phase)
            && !self.urgent
            && !(self.changed && due)
        {
            return Ok(());
        }
        let text = |value: Option<i64>| value.map(|ms| ms.to_string());
        board.report(
            &[
                (key::PHASE, Some(self.phase.name().to_owned())),
                (key::ERROR, self.error.clone()),
                (key::BACKOFF_UNTIL, text(self.backoff_until)),
                (key::LAST_CHECK, text(self.last_check)),
                (key::LAST_PUBLISH, text(self.last_publish)),
                (key::LAST_APPLY, text(self.last_apply)),
            ],
            Some(&self.transfers),
            at,
        )?;
        self.written_phase = Some(self.phase.clone());
        self.written_at = Some(now);
        self.changed = false;
        self.urgent = false;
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
                backoff: Some((7, "down")),
                capturing: true,
                ..Activity::default()
            }),
            Phase::Backoff {
                until_ms: 7,
                error: "down".to_owned()
            }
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

    #[test]
    fn checked_flushes_immediately_without_waiting_for_the_one_second_throttle() {
        let dir = tempfile::tempdir().expect("scratch");
        let mut board = Board::open(dir.path()).expect("board");
        let mut reporter = Reporter::new();
        let t0 = Instant::now();
        reporter.set_phase(Phase::Publishing);
        reporter
            .flush(&mut board, t0, 1_000)
            .expect("initial flush");

        reporter.checked(1_050);
        // Same phase, only 50 ms later (well within EVERY = 1 s): `last_check`
        // must still flush immediately so a receiver freshness wait sees it.
        reporter
            .flush(&mut board, t0 + Duration::from_millis(50), 1_050)
            .expect("flush after checked");
        let values = board.status_values().expect("status");
        assert_eq!(
            values.get(key::LAST_CHECK).map(String::as_str),
            Some("1050")
        );
    }
}
