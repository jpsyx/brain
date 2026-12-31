//! Recording completed pass, poll, and mid-pass publish attempts with their
//! remote call counts (plan unit M7.1).

use super::pass::{Pass, PassCounts};
use super::serve::Loop;
use crate::engine::StepReport;
use crate::ledger::requests::DONE;
use crate::ledger::status::AttemptDetail;
use crate::remote::RemoteCounts;

/// What the loop observed right before calling `Engine::step`.
#[derive(Clone, Copy, Debug)]
pub(super) struct StepStart {
    pub wall_ms: i64,
    pub remote: RemoteCounts,
    pub was_first: bool,
}

impl Loop<'_> {
    /// Notes step counts on the running pass or poll, and records a
    /// `"publish"` attempt when a capture that joined a busy pass finishes
    /// its head put while the pass itself stays in flight.
    pub(super) fn note_attempt_step(
        &mut self,
        report: &StepReport,
        start: StepStart,
        remote_after: RemoteCounts,
        wall: i64,
    ) -> anyhow::Result<()> {
        let mut joined_published = None;
        if let Some(pass) = self.pass.as_mut() {
            pass.counts.note(report);
            if !start.was_first
                && !report.settled
                && report.captured > 0
                && pass.joined_publish.is_none()
            {
                pass.joined_publish = Some((start.wall_ms, start.remote, report.captured));
            }
            if !report.settled
                && report.published > 0
                && let Some((started, before, captured)) = pass.joined_publish.take()
            {
                joined_published = Some((started, before, captured, report.published));
            }
        } else if self.poll_started.is_some() {
            self.poll_counts.note(report);
        }
        if let Some((started, before, captured, published)) = joined_published {
            let detail = AttemptDetail::from_pass(
                remote_after.since(before),
                PassCounts {
                    captured,
                    published,
                    ..PassCounts::default()
                },
            );
            let json = serde_json::to_string(&detail)?;
            self.board
                .record_attempt(started, wall, "publish", DONE, Some(&json))?;
        }
        Ok(())
    }

    /// Records a finished `"pass"` attempt with its remote call delta.
    pub(super) fn record_pass_done(
        &mut self,
        pass: &Pass,
        remote_after: RemoteCounts,
        wall: i64,
    ) -> anyhow::Result<()> {
        let detail = AttemptDetail::from_pass(remote_after.since(pass.remote_before), pass.counts);
        let json = serde_json::to_string(&detail)?;
        self.board
            .record_attempt(pass.started_ms, wall, "pass", DONE, Some(&json))
    }

    /// Records a finished `"poll"` attempt outside a pass, if one was running.
    pub(super) fn record_poll_done(
        &mut self,
        remote_after: RemoteCounts,
        wall: i64,
    ) -> anyhow::Result<()> {
        let Some((started, before)) = self.poll_started.take() else {
            return Ok(());
        };
        let counts = std::mem::take(&mut self.poll_counts);
        let detail = AttemptDetail::from_pass(remote_after.since(before), counts);
        let json = serde_json::to_string(&detail)?;
        self.board
            .record_attempt(started, wall, "poll", DONE, Some(&json))
    }
}
