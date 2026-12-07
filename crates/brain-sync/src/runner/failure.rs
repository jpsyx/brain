//! How the runner takes a failure (plan units M4.2 and M5.2): a failed
//! step backs everything off and keeps its requests open; a failed discover
//! cycle in a step that otherwise went on backs off the poll only.

use super::serve::Loop;
use crate::clock::{Clock, SystemClock};
use crate::ledger::requests::FAILED;
use crate::scheduler::ScheduleEvent;

impl Loop<'_> {
    /// A step failed: its requests keep `done` empty and get the error,
    /// and the scheduler backs off.
    pub(super) fn failed(&mut self, error: &str) -> anyhow::Result<()> {
        let now = self.now();
        let wall = SystemClock.now_ms();
        let jitter = self.jitter();
        self.feed(ScheduleEvent::PassFailed { now, jitter });
        let ran_pass = self.pass.is_some();
        let (started, phase) = match self.pass.take() {
            Some(pass) => {
                self.board.fail_requests(&pass.covers, error)?;
                (pass.started_ms, "pass")
            }
            None => (wall, "poll"),
        };
        self.board
            .record_attempt(started, wall, phase, FAILED, Some(error))?;
        self.polling = false;
        self.start_poll = false;
        self.pending_discover = false;
        self.poll_started = None;
        self.poll_counts = super::pass::PassCounts::default();
        self.discovered = 0;
        // Stepping resumes at the retry time while the pass's work waits or
        // transfers may still run. A failed poll with neither leaves the
        // runner idle, so it can exit once no frontend is alive.
        self.busy = ran_pass || self.in_flight > 0;
        let until = self.schedule.retry_at().map(|at| {
            let wait = i64::try_from(at.saturating_sub(now).as_millis()).unwrap_or(i64::MAX);
            wall.saturating_add(wait)
        });
        self.log(&format!(
            "brain-sync step failed phase={phase} backoff_until_ms={until:?}: {error}"
        ));
        self.reporter.failed(error.to_owned(), until);
        Ok(())
    }

    /// A discover cycle failed while the rest of the step went on (M5.2):
    /// only the poll backs off. The running pass keeps the error for the
    /// requests that asked for a discover; a poll records a failed attempt.
    pub(super) fn poll_failed(&mut self, error: &str) -> anyhow::Result<()> {
        let now = self.now();
        let wall = SystemClock.now_ms();
        let jitter = self.jitter();
        self.feed(ScheduleEvent::PollFailed { now, jitter });
        self.polling = false;
        self.start_poll = false;
        self.pending_discover = false;
        self.poll_started = None;
        self.poll_counts = super::pass::PassCounts::default();
        self.discovered = 0;
        match self.pass.as_mut() {
            Some(pass) => pass.discover_error = Some(error.to_owned()),
            None => self
                .board
                .record_attempt(wall, wall, "poll", FAILED, Some(error))?,
        }
        let until = self.schedule.poll_retry_at().map(|at| {
            let wait = i64::try_from(at.saturating_sub(now).as_millis()).unwrap_or(i64::MAX);
            wall.saturating_add(wait)
        });
        self.log(&format!(
            "brain-sync poll failed backoff_until_ms={until:?}: {error}"
        ));
        self.reporter.failed(error.to_owned(), until);
        Ok(())
    }
}
