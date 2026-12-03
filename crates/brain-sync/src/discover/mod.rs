//! The discover pump (design 4.5, plan units M1.6, M2.3 and M2.5): list
//! `heads/`, fetch the heads that changed, fetch the segments past each
//! cursor, and insert each segment with its cursor in one transaction, in
//! sequence order, reading it line by line. Every fetch is a job in the
//! control download slot, one at a time, stream after stream.
//!
//! A head that does not list the segments back to the cursor hands its
//! stream over to a catch-up beside the cycle (`catch_up`, M7.6 B9), which
//! lists the stream's log in the listing slot. Before first contact the
//! cycle waits for every handed-over stream (C16) and takes its listed
//! segments as soon as they are known. After it the cycle completes without
//! the stream, and a ready catch-up joins later cycles with its listed
//! segments, at most `CATCH_UP_SLICE` per cycle, after which its head is
//! fetched again.
//!
//! A line of an unknown kind is recorded as an `unreadable_revision` row at
//! `<stream>:<seq>` and the cursor moves past it (C11). A stream that cannot
//! be read (a line that does not decode, a gap, a head that does not parse or
//! went back) is stopped for this cycle with an `unreadable_revision` row at
//! `<stream>`, and read again on the next cycle; it does not keep the cycle
//! from completing, so first contact never waits on it. A failed fetch stops
//! its stream too and is the step's error once the cycle ends.

mod apply;
mod catch_up;
mod cover;
mod stream;

use std::collections::{BTreeMap, BTreeSet};

use anyhow::bail;

use crate::engine::Ctx;
use crate::ledger::PendingKind;
use crate::model::StreamId;
use crate::remote::JobId;
use crate::testing::Crashed;
use crate::transfer::{Poll, Slot};
use apply::stream_of;
use catch_up::CatchUp;
use stream::{Phase, StreamWork};

/// The discover pump: at most one cycle, and the catch-ups beside it.
#[derive(Default)]
pub(crate) struct Discoverer {
    cycle: Option<Cycle>,
    /// The streams a cycle handed over, by stream.
    catch_ups: BTreeMap<StreamId, CatchUp>,
}

#[derive(Default)]
struct Cycle {
    streams: Vec<StreamWork>,
    /// The running fetch and the index of the stream it is for.
    job: Option<(JobId, usize)>,
}

/// What one pump call did.
#[derive(Default)]
pub(crate) struct Found {
    /// Revisions new to the ledger.
    pub inserted: usize,
    /// The cycle ended with every stream consumed.
    pub completed: bool,
    /// After first contact a catch-up's listing failed and the catch-up was
    /// dropped.
    pub catch_up_error: Option<String>,
}

impl Discoverer {
    /// A cycle runs.
    pub fn busy(&self) -> bool {
        self.cycle.is_some()
    }

    /// At least one stream is being caught up.
    pub fn catching_up(&self) -> bool {
        !self.catch_ups.is_empty()
    }

    /// At least one catch-up waits for a cycle to apply its segments.
    pub fn has_ready(&self) -> bool {
        self.catch_ups.values().any(CatchUp::ready)
    }

    /// Downloads wait for discover only before first contact (`contacted`
    /// false), when nothing installs until the first cycle completes and a
    /// joining Mac must never download a superseded version (design 4.5).
    /// After it no discover state holds them (M7.6 B12).
    pub fn holds_downloads(&self, contacted: bool) -> bool {
        !contacted && (self.cycle.is_some() || !self.catch_ups.is_empty())
    }

    /// Lists the heads and queues each one that changed. A stream with a
    /// ready catch-up joins with its listed segments, whatever its head
    /// says: after first contact (`contacted`) at most a slice of them,
    /// before it all; one whose catch-up is still queued or listing is
    /// skipped. A catch-up whose stream is gone from `heads/` is dropped,
    /// unless its listing runs.
    pub fn start(&mut self, ctx: &Ctx<'_>, contacted: bool) -> anyhow::Result<()> {
        let own = ctx.ledger.stream();
        let mut listed = BTreeSet::new();
        let mut queued = Vec::new();
        for entry in ctx.remote.list("heads")? {
            let Some(stream) = stream_of(&entry.key) else {
                continue;
            };
            if stream == own {
                continue;
            }
            listed.insert(stream);
            let seen = (entry.mod_time_ms, entry.size);
            match self.catch_ups.get(&stream) {
                Some(catch_up) if catch_up.ready() => {
                    queued.push((stream, seen, true));
                    continue;
                }
                Some(_) => continue,
                None => {}
            }
            let cursor = ctx.ledger.cursor(stream)?;
            if cursor.is_some_and(|cursor| {
                cursor.head_mtime_ms == Some(entry.mod_time_ms)
                    && cursor.head_size == Some(entry.size)
            }) {
                continue;
            }
            queued.push((stream, seen, false));
        }
        // Taken only once nothing above failed, so a failed start loses no
        // ready catch-up.
        let slice = contacted.then(|| ctx.hooks.catch_up_slice.unwrap_or(catch_up::CATCH_UP_SLICE));
        let streams = queued
            .into_iter()
            .map(|(stream, seen, joins)| {
                let taken = joins
                    .then(|| catch_up::take_ready(&mut self.catch_ups, stream, slice))
                    .flatten();
                StreamWork {
                    stream,
                    seen,
                    phase: taken.map_or(Phase::Head, |(fetches, then)| {
                        Phase::Segments(fetches, then)
                    }),
                }
            })
            .collect();
        self.catch_ups
            .retain(|stream, catch_up| catch_up.listing() || listed.contains(stream));
        self.cycle = Some(Cycle { streams, job: None });
        Ok(())
    }

    /// Harvests the running fetch, advances the catch-ups, and starts the
    /// next fetch. When the cycle ends, the consumed heads are recorded and
    /// any failed stream is an error. Before first contact (`contacted`
    /// false) a failed catch-up listing is the step's error while the cycle
    /// goes on, and a handed-over stream takes its catch-up's segments as
    /// soon as they are ready.
    pub fn pump(&mut self, ctx: &mut Ctx<'_>, contacted: bool) -> anyhow::Result<Found> {
        let mut found = Found::default();
        if let Some(cycle) = self.cycle.as_mut() {
            if let Some((job, index)) = cycle.job.take() {
                let work = &mut cycle.streams[index];
                match ctx.transfers.poll(ctx.remote, job) {
                    Poll::Running => cycle.job = Some((job, index)),
                    Poll::Done => match work.fetched(ctx, &mut found.inserted) {
                        Err(error) if error.is::<Crashed>() => return Err(error),
                        Err(error) => work.phase = Phase::stopped(&error),
                        Ok(Some(gap)) => {
                            work.phase = catch_up::hand_over(
                                &mut self.catch_ups,
                                ctx,
                                contacted,
                                work.stream,
                                gap,
                            );
                        }
                        Ok(None) => {}
                    },
                    Poll::Failed(error) => work.phase = Phase::Failed(format!("{error:#}")),
                    // Fetched again below.
                    Poll::Lost => {}
                }
            }
        }
        let listing_failed = catch_up::pump(&mut self.catch_ups, ctx, contacted, &mut found)?;
        let Some(cycle) = self.cycle.as_mut() else {
            if let Some(why) = listing_failed {
                bail!("{why}");
            }
            return Ok(found);
        };
        if !contacted {
            for work in &mut cycle.streams {
                if matches!(work.phase, Phase::Deferred) {
                    if let Some((fetches, then)) =
                        catch_up::take_ready(&mut self.catch_ups, work.stream, None)
                    {
                        work.phase = Phase::Segments(fetches, then);
                    }
                }
            }
        }
        // The publisher's own-head check goes first: it is one fetch, and
        // publishing waits for it.
        if cycle.job.is_none()
            && ctx.transfers.free(Slot::ControlDown)
            && !ctx.transfers.wanted(Slot::ControlDown)
        {
            if let Some(index) = cycle.streams.iter().position(|work| work.phase.open()) {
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
        // Before first contact the cycle waits for every handed-over stream
        // (C16); after it, such a stream ends the cycle like a consumed one.
        let waits = |work: &StreamWork| {
            work.phase.open()
                || (!contacted
                    && matches!(work.phase, Phase::Deferred)
                    && self.catch_ups.contains_key(&work.stream))
        };
        if cycle.job.is_some() || cycle.streams.iter().any(waits) {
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
            // A slice that stopped leaves the rest of its catch-up past the
            // durable cursor: the head, still unconsumed, hands the stream
            // over again from that cursor on a later cycle.
            if matches!(work.phase, Phase::Failed(_) | Phase::Unreadable(_))
                && self.catch_ups.get(&work.stream).is_some_and(CatchUp::ready)
            {
                self.catch_ups.remove(&work.stream);
            }
            match work.phase {
                Phase::Failed(why) => failures.push(format!("stream {name}: {why}")),
                Phase::Unreadable(why) => {
                    ctx.ledger
                        .set_pending(&name, PendingKind::UnreadableRevision, &why, now)?;
                }
                Phase::Done => {
                    ctx.ledger
                        .set_head_seen(work.stream, work.seen.0, work.seen.1)?;
                    ctx.ledger
                        .clear_pending(&name, &[PendingKind::UnreadableRevision])?;
                }
                // Handed to a catch-up: the head is not seen and the row is
                // left as it is. An open phase never ends a cycle.
                Phase::Deferred | Phase::Head | Phase::Segments(..) => {}
            }
        }
        if !failures.is_empty() {
            // Reported once, with the cycle's failure.
            failures.extend(found.catch_up_error.take());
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
    use std::collections::BTreeMap;

    use super::catch_up::CatchUp;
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
        let catching_up = Discoverer {
            catch_ups: BTreeMap::from([(
                StreamId(uuid::Uuid::from_u128(2)),
                CatchUp::queued(0, 70),
            )]),
            ..Discoverer::default()
        };
        let cycling = Discoverer {
            cycle: Some(fetching_cycle()),
            ..Discoverer::default()
        };
        let cases = [
            ("nothing", Discoverer::default(), false),
            ("a cycle", cycling, true),
            ("a catch-up", catching_up, true),
        ];
        for (what, discoverer, before) in cases {
            assert_eq!(
                discoverer.holds_downloads(false),
                before,
                "{what}, before contact"
            );
            assert!(!discoverer.holds_downloads(true), "{what}, after contact");
        }
    }
}
