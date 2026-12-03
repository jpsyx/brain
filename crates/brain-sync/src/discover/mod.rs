//! The discover pump (design 4.5, plan units M1.6, M2.3 and M2.5): list
//! `heads/`, fetch the heads that changed, fetch the segments past each
//! cursor, and insert each segment with its cursor in one transaction, in
//! sequence order, reading it line by line. Every fetch is a job in the
//! control download slot, one at a time, stream after stream. A head that
//! does not list the segments back to the cursor has its stream's log listed
//! by a job in the listing slot meanwhile (`listing`, M7.5).
//!
//! A line of an unknown kind is recorded as an `unreadable_revision` row at
//! `<stream>:<seq>` and the cursor moves past it (C11). A stream that cannot
//! be read (a line that does not decode, a gap, a head that does not parse or
//! went back) is stopped for this cycle with an `unreadable_revision` row at
//! `<stream>`, and read again on the next cycle; it does not keep the cycle
//! from completing, so first contact never waits on it. A failed fetch stops
//! its stream too and is the step's error once the cycle ends; so, after
//! first contact, does a listing that fails or cannot run (`listing`).

mod apply;
mod cover;
mod listing;
mod stream;

use anyhow::bail;

use crate::engine::Ctx;
use crate::ledger::PendingKind;
use crate::remote::JobId;
use crate::testing::Crashed;
use crate::transfer::{Poll, Slot};
use apply::stream_of;
use stream::{Phase, StreamWork};

/// The discover pump. At most one cycle runs.
#[derive(Default)]
pub(crate) struct Discoverer {
    cycle: Option<Cycle>,
}

#[derive(Default)]
struct Cycle {
    streams: Vec<StreamWork>,
    /// The running fetch and the index of the stream it is for.
    job: Option<(JobId, usize)>,
    /// The running listing of a stream's log and the index of the stream.
    listing: Option<(JobId, usize)>,
}

/// What one pump call did.
#[derive(Default)]
pub(crate) struct Found {
    /// Revisions new to the ledger.
    pub inserted: usize,
    /// The cycle ended with every stream consumed.
    pub completed: bool,
}

impl Discoverer {
    pub fn busy(&self) -> bool {
        self.cycle.is_some()
    }

    /// Downloads wait for discover only before first contact (`contacted`
    /// false), when nothing installs until the first cycle completes and a
    /// joining Mac must never download a superseded version (design 4.5).
    /// After it no discover state holds them (M7.6 B12).
    pub fn holds_downloads(&self, contacted: bool) -> bool {
        !contacted && self.cycle.is_some()
    }

    /// Lists the heads and queues each one that changed.
    pub fn start(&mut self, ctx: &Ctx<'_>) -> anyhow::Result<()> {
        let own = ctx.ledger.stream();
        let mut streams = Vec::new();
        for entry in ctx.remote.list("heads")? {
            let Some(stream) = stream_of(&entry.key) else {
                continue;
            };
            if stream == own {
                continue;
            }
            let cursor = ctx.ledger.cursor(stream)?;
            if cursor.is_some_and(|cursor| {
                cursor.head_mtime_ms == Some(entry.mod_time_ms)
                    && cursor.head_size == Some(entry.size)
            }) {
                continue;
            }
            streams.push(StreamWork {
                stream,
                seen: (entry.mod_time_ms, entry.size),
                phase: Phase::Head,
            });
        }
        self.cycle = Some(Cycle {
            streams,
            job: None,
            listing: None,
        });
        Ok(())
    }

    /// Harvests the running fetch and starts the next one, and advances the
    /// listing of a stream's log. When the cycle ends, the consumed heads
    /// are recorded and any failed stream is an error. Before first contact
    /// (`contacted` false) a failed listing is the step's error while the
    /// cycle goes on.
    pub fn pump(&mut self, ctx: &mut Ctx<'_>, contacted: bool) -> anyhow::Result<Found> {
        let Some(cycle) = self.cycle.as_mut() else {
            return Ok(Found::default());
        };
        let mut found = Found::default();
        if let Some((job, index)) = cycle.job.take() {
            let work = &mut cycle.streams[index];
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => cycle.job = Some((job, index)),
                Poll::Done => match work.fetched(ctx, &mut found.inserted) {
                    Err(error) if error.is::<Crashed>() => return Err(error),
                    Err(error) => work.phase = Phase::stopped(&error),
                    Ok(()) => {}
                },
                Poll::Failed(error) => work.phase = Phase::Failed(format!("{error:#}")),
                // Fetched again below.
                Poll::Lost => {}
            }
        }
        let listing_failed = cycle.list(ctx, contacted);
        // The publisher's own-head check goes first: it is one fetch, and
        // publishing waits for it.
        if cycle.job.is_none()
            && ctx.transfers.free(Slot::ControlDown)
            && !ctx.transfers.wanted(Slot::ControlDown)
        {
            if let Some(index) = cycle.streams.iter().position(|work| work.phase.fetching()) {
                let work = &mut cycle.streams[index];
                match work.fetch(ctx) {
                    Ok(Some(job)) => cycle.job = Some((job, index)),
                    Ok(None) => {}
                    Err(error) => work.phase = Phase::Failed(format!("{error:#}")),
                }
            }
        }
        if let Some(why) = listing_failed {
            bail!("{why}");
        }
        if cycle.job.is_some()
            || cycle.listing.is_some()
            || cycle.streams.iter().any(|work| work.phase.open())
        {
            return Ok(found);
        }
        let now = ctx.clock.now_ms();
        let mut failures = Vec::new();
        for work in self
            .cycle
            .take()
            .into_iter()
            .flat_map(|cycle| cycle.streams)
        {
            let name = work.stream.to_string();
            match work.phase {
                Phase::Failed(why) => failures.push(format!("stream {name}: {why}")),
                Phase::Unreadable(why) => {
                    ctx.ledger
                        .set_pending(&name, PendingKind::UnreadableRevision, &why, now)?;
                }
                _ => {
                    ctx.ledger
                        .set_head_seen(work.stream, work.seen.0, work.seen.1)?;
                    ctx.ledger
                        .clear_pending(&name, &[PendingKind::UnreadableRevision])?;
                }
            }
        }
        if !failures.is_empty() {
            bail!(
                "discover stopped {} stream(s): {}",
                failures.len(),
                failures.join("; ")
            );
        }
        found.completed = true;
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::stream::{Phase, StreamWork};
    use super::*;
    use crate::model::StreamId;

    /// A cycle about to fetch one stream's head.
    fn fetching_cycle() -> Cycle {
        Cycle {
            streams: vec![StreamWork {
                stream: StreamId(uuid::Uuid::from_u128(1)),
                seen: (0, 0),
                phase: Phase::Head,
            }],
            ..Cycle::default()
        }
    }

    #[test]
    fn holds_downloads_only_before_contact() {
        let idle = Discoverer::default();
        let cycling = Discoverer {
            cycle: Some(fetching_cycle()),
        };
        assert!(!idle.holds_downloads(false) && !idle.holds_downloads(true));
        assert!(
            cycling.holds_downloads(false),
            "before contact a cycle holds downloads"
        );
        assert!(
            !cycling.holds_downloads(true),
            "after contact no discover state does"
        );
    }
}
