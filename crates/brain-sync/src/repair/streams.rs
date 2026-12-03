//! Listing `heads/`, and each stream's log, listed by a job in the listing
//! slot (M7.6 B11), checked for sequences its segments do not cover.

use std::collections::VecDeque;

use anyhow::Context as _;

use super::coverage::Coverage;
use super::own_head::last_durable;
use super::{Repair, Stage};
use crate::engine::Ctx;
use crate::model::StreamId;
use crate::remote::JobId;
use crate::transfer::{Poll, Slot};

/// Where a stream's log check stands after one pump.
enum Listed {
    /// Still waiting: for its turn when no job runs, or for the job.
    Waiting(Option<JobId>),
    /// The log was read and its gaps reported.
    Read,
}

impl Repair {
    /// One pump of `stream`'s log check: wait for the listing slot's turn,
    /// start the listing, poll it, or read its names once it is done, and
    /// leave the next stage in `self.stage`. A listing that fails to start or
    /// to finish, or whose names cannot be read, waits the retry delay; each
    /// failure, and a start that failed reading the remote's generation, is
    /// returned once.
    pub(super) fn log(
        &mut self,
        ctx: &mut Ctx<'_>,
        stream: StreamId,
        bound: u64,
        job: Option<JobId>,
        rest: VecDeque<(StreamId, u64)>,
    ) -> anyhow::Result<()> {
        let label = label(stream);
        let now = ctx.clock.now_ms();
        let listed = match job {
            None => start(ctx, stream, &label, now).map(Listed::Waiting),
            Some(job) => self
                .read(ctx, stream, bound, job, &label)
                .inspect_err(|_| ctx.transfers.failed([label.as_str()], now)),
        };
        let (job, result) = match listed {
            Ok(Listed::Read) => {
                self.stage = Stage::Streams(rest);
                return Ok(());
            }
            Ok(Listed::Waiting(job)) => (job, Ok(())),
            Err(error) => (None, Err(error)),
        };
        self.stage = Stage::Log {
            stream,
            bound,
            job,
            rest,
        };
        result
    }

    /// Polls the listing of `stream`'s log, and once it is done reads its
    /// names through a [`Coverage`] and reports the gaps up to `bound`.
    fn read(
        &mut self,
        ctx: &mut Ctx<'_>,
        stream: StreamId,
        bound: u64,
        job: JobId,
        label: &str,
    ) -> anyhow::Result<Listed> {
        match ctx.transfers.poll(ctx.remote, job) {
            Poll::Running => Ok(Listed::Waiting(Some(job))),
            Poll::Lost => Ok(Listed::Waiting(None)),
            Poll::Failed(error) => Err(error),
            Poll::Done => {
                let mut coverage = Coverage::new(bound);
                ctx.remote
                    .listed_names(job, &mut |name| coverage.offer(name))
                    .with_context(|| format!("reading {label}"))?;
                ctx.transfers.succeeded([label]);
                self.report.streams += 1;
                for (first, last) in coverage.gaps() {
                    self.report
                        .gaps
                        .push(format!("stream {stream}: sequences {first} to {last}"));
                }
                Ok(Listed::Read)
            }
        }
    }
}

/// The label of the listing of `stream`'s log, as transfers show it.
fn label(stream: StreamId) -> String {
    format!("the repair listing of logs/{stream}/")
}

/// Queues for the listing slot and starts the listing of `stream`'s log when
/// its turn comes. `None` while it waits. Only a listing that failed to
/// start waits the retry delay: a start that failed before it, reading the
/// remote's generation, is tried again on the next step.
fn start(
    ctx: &mut Ctx<'_>,
    stream: StreamId,
    label: &str,
    now_ms: i64,
) -> anyhow::Result<Option<JobId>> {
    ctx.transfers.queue(Slot::Listing, label);
    if !ctx.transfers.turn(Slot::Listing, label, now_ms) {
        return Ok(None);
    }
    let prefix = format!("logs/{stream}");
    let mut listing_failed = false;
    let started = ctx.transfers.start(
        ctx.remote,
        Slot::Listing,
        label.to_owned(),
        None,
        |remote| {
            let started = remote.start_list_names(&prefix);
            listing_failed = started.is_err();
            started
        },
    );
    if listing_failed {
        ctx.transfers.failed([label], now_ms);
    }
    started.with_context(|| format!("starting {label}"))
}

/// Lists `heads/`: every stream, with the last sequence this Mac knows of
/// it.
pub(super) fn streams(ctx: &Ctx<'_>) -> anyhow::Result<VecDeque<(StreamId, u64)>> {
    let own = ctx.ledger.stream();
    let mut out = VecDeque::new();
    for entry in ctx.remote.list("heads")? {
        let Some(stream) = entry
            .key
            .strip_prefix("heads/")
            .and_then(|name| name.strip_suffix(".json"))
            .and_then(|name| name.parse::<StreamId>().ok())
        else {
            continue;
        };
        let bound = if stream == own {
            last_durable(ctx)?
        } else {
            ctx.ledger.cursor(stream)?.map_or(0, |cursor| cursor.seq)
        };
        out.push_back((stream, bound));
    }
    Ok(out)
}
