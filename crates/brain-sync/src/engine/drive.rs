//! Driving the engine (plan contract 5.8): `run_until_settled` for tests,
//! the example binary and foreground commands, and the discover stage of a
//! step, whose failure after first contact does not fail the step (M5.2).

use std::thread;
use std::time::{Duration, Instant};

use anyhow::bail;

use super::{Ctx, Engine};
use crate::discover::{Discoverer, Found};
use crate::engine::{Capture, StepReport, Work};
use crate::materialize::Materializer;
use crate::testing::Crashed;

impl Engine {
    /// Calls `step` until settled, sleeping 5 ms between steps. Passes
    /// `discover` and a reconcile capture on the first pass only; later
    /// passes capture hints. For tests, the example binary and foreground
    /// commands.
    pub fn run_until_settled(
        &mut self,
        work: &Work,
        timeout: Duration,
    ) -> anyhow::Result<StepReport> {
        let started = Instant::now();
        let mut total = StepReport::default();
        let mut pass = *work;
        loop {
            let report = self.step(&pass)?;
            total.captured += report.captured;
            total.hashed += report.hashed;
            total.published += report.published;
            total.discovered += report.discovered;
            total.checked |= report.checked;
            total.repaired = report.repaired.or(total.repaired);
            if let Some(error) = report.discover_error {
                bail!("{error}");
            }
            total.applied.extend(report.applied);
            total.deferred = report.deferred;
            total.in_flight = report.in_flight;
            total.transfers = report.transfers;
            total.settled = report.settled;
            if total.settled {
                return Ok(total);
            }
            if started.elapsed() >= timeout {
                bail!("the engine did not settle within {timeout:?}");
            }
            thread::sleep(Duration::from_millis(5));
            pass = Work {
                capture: if work.capture == Capture::None {
                    Capture::None
                } else {
                    Capture::Hints
                },
                discover: false,
                ..*work
            };
        }
    }
}

/// The retry key of the `heads/` listing a cycle starts with. A cycle that
/// only a ready catch-up would start waits for it after a failure, so a
/// failing `heads/` is not listed on every step (M7.6 B9).
pub(super) const HEADS: &str = "heads/";

/// True when this step starts a discover cycle: none runs, and one was
/// requested, or a catch-up is ready and `heads/` may be listed again.
pub(super) fn starts(discoverer: &Discoverer, requested: bool, ctx: &Ctx<'_>) -> bool {
    !discoverer.busy()
        && (requested
            || (discoverer.has_ready() && ctx.transfers.may_start(HEADS, ctx.clock.now_ms())))
}

/// Starts a discover cycle when `start`, then pumps the running one and the
/// catch-ups. Parked blobs are tried again only when `unpark`: a cycle a
/// poll or a request starts, never one that only applies a catch-up's next
/// slice, so a long catch-up does not `stat` them every few seconds (M7.6
/// B9).
pub(super) fn discover(
    discoverer: &mut Discoverer,
    materializer: &mut Materializer,
    start: bool,
    unpark: bool,
    contacted: bool,
    ctx: &mut Ctx<'_>,
) -> anyhow::Result<Found> {
    if start {
        if let Err(error) = discoverer.start(ctx, contacted) {
            ctx.transfers.failed([HEADS], ctx.clock.now_ms());
            return Err(error);
        }
        ctx.transfers.succeeded([HEADS]);
        if unpark {
            materializer.unpark();
        }
    }
    discoverer.pump(ctx, contacted)
}

/// True for a test hook's simulated crash, which no caller may absorb.
pub(super) fn crashed(error: &anyhow::Error) -> bool {
    error.chain().any(<dyn std::error::Error>::is::<Crashed>)
}
