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
//! fetched again. A catch-up that fails after first contact is reported
//! with the end of a cycle, and its stream waits before it is handed over
//! again (`failures`, review I1); one that finds its stream unreadable makes
//! it wait too (whole-spec review I-A).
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
mod failures;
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
use failures::Failures;
use stream::{Phase, Slice, StreamWork};

/// The retry key of the `heads/` listing a cycle starts with. A cycle that
/// no poll or request asked for waits it out after a failure, so a failing
/// `heads/` is not listed on every step (M7.6 B9, plan D8).
pub(crate) const HEADS: &str = "heads/";

/// The discover pump: at most one cycle, and the catch-ups beside it.
#[derive(Default)]
pub(crate) struct Discoverer {
    cycle: Option<Cycle>,
    /// The streams a cycle handed over, by stream.
    catch_ups: BTreeMap<StreamId, CatchUp>,
    /// The catch-ups that failed, or found their stream unreadable.
    failures: Failures,
    /// After first contact the last cycle start failed to list `heads/`, so
    /// no cycle can apply a ready catch-up yet (whole-spec review I-B).
    stalled: bool,
}

#[derive(Default)]
struct Cycle {
    /// A poll or a request started it, not the engine for a catch-up.
    requested: bool,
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
}

impl Discoverer {
    /// A cycle runs.
    pub fn busy(&self) -> bool {
        self.cycle.is_some()
    }

    /// At least one stream is being caught up, or a failed catch-up waits
    /// for a cycle's end to report it. A ready catch-up does not count while
    /// `heads/` cannot be listed after first contact: no cycle can apply it,
    /// so a pass settles with that discover error instead of waiting offline
    /// for good (whole-spec review I-B). It is kept, and the next cycle that
    /// lists `heads/` applies it.
    pub fn catching_up(&self) -> bool {
        self.catch_ups
            .values()
            .any(|catch_up| !(self.stalled && catch_up.ready()))
            || self.failures.unreported()
    }

    /// At least one catch-up waits for a cycle to apply its segments.
    pub fn has_ready(&self) -> bool {
        self.catch_ups.values().any(CatchUp::ready)
    }

    /// A cycle should start though no poll or request asked for one: a
    /// catch-up is ready, or a failed one waits to be reported.
    pub fn wants_cycle(&self) -> bool {
        self.has_ready() || self.failures.unreported()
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
    /// unless its listing runs, and leaves the listing slot's queue (M7.6
    /// B11). Only a failed listing of `heads/` waits its retry delay, and it
    /// carries the failed catch-ups no cycle reported; after first contact
    /// it also stalls the ready catch-ups until a start lists `heads/`.
    /// `requested` when a poll or a request starts it.
    pub fn start(
        &mut self,
        ctx: &mut Ctx<'_>,
        contacted: bool,
        requested: bool,
    ) -> anyhow::Result<()> {
        let heads = match ctx.remote.list("heads") {
            Ok(heads) => heads,
            Err(error) => {
                self.stalled = contacted;
                ctx.transfers.failed([HEADS], ctx.clock.now_ms());
                match self.failures.report() {
                    Some(caught) => bail!("{error}; {caught}"),
                    None => return Err(error.into()),
                }
            }
        };
        ctx.transfers.succeeded([HEADS]);
        self.stalled = false;
        let own = ctx.ledger.stream();
        let mut listed = BTreeSet::new();
        let mut queued = Vec::new();
        for entry in heads {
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
                    .then(|| {
                        catch_up::take_ready(&mut self.catch_ups, ctx.transfers, stream, slice)
                    })
                    .flatten();
                let (phase, slice) = taken.map_or((Phase::Head, Slice::None), |(fetches, then)| {
                    (Phase::Segments(fetches, then), Slice::Running)
                });
                StreamWork {
                    stream,
                    seen,
                    phase,
                    slice,
                }
            })
            .collect();
        let gone: Vec<StreamId> = self
            .catch_ups
            .iter()
            .filter(|(stream, catch_up)| !catch_up.listing() && !listed.contains(stream))
            .map(|(stream, _)| *stream)
            .collect();
        for stream in gone {
            catch_up::remove(&mut self.catch_ups, ctx.transfers, stream);
        }
        self.failures.keep_listed(&listed);
        self.cycle = Some(Cycle {
            requested,
            streams,
            job: None,
        });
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
            let requested = cycle.requested;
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
                                &self.failures,
                                ctx,
                                (contacted, requested),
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
        let listing_failed =
            catch_up::pump(&mut self.catch_ups, &mut self.failures, ctx, contacted)?;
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
                        catch_up::take_ready(&mut self.catch_ups, ctx.transfers, work.stream, None)
                    {
                        work.phase = Phase::Segments(fetches, then);
                        work.slice = Slice::Running;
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
        // A failed catch-up is reported with this cycle's end, apart from
        // the streams it stopped.
        let caught = self.failures.report();
        let mut failures = Vec::new();
        for work in self
            .cycle
            .take()
            .into_iter()
            .flat_map(|cycle| cycle.streams)
        {
            let name = work.stream.to_string();
            match work.slice {
                // A slice that stopped leaves the rest of its catch-up past
                // the durable cursor (plan D10): the head, still unconsumed,
                // hands the stream over again from that cursor on a later
                // cycle. A listing one is kept so its job is harvested.
                Slice::Running => {
                    let catch_up = self.catch_ups.get(&work.stream);
                    if catch_up.is_some_and(|catch_up| !catch_up.listing()) {
                        catch_up::remove(&mut self.catch_ups, ctx.transfers, work.stream);
                    }
                    // A failed one waits like a failed listing (slice review
                    // A1), an unreadable one like an unreadable listing
                    // (whole-spec review I-A).
                    match &work.phase {
                        Phase::Failed(why) if contacted => {
                            self.failures.slice_failed(work.stream, why.clone(), now);
                        }
                        Phase::Unreadable(why) => {
                            self.failures.unreadable(work.stream, why.clone(), now);
                        }
                        _ => {}
                    }
                }
                Slice::Applied => self.failures.forget(work.stream),
                Slice::None => {}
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
                    self.failures.forget(work.stream);
                }
                // Handed to a catch-up: the head is not seen and the row is
                // left as it is. An open phase never ends a cycle.
                Phase::Deferred | Phase::Head | Phase::Segments(..) => {}
            }
        }
        let stopped = (!failures.is_empty()).then(|| {
            format!(
                "discover stopped {} stream(s): {}",
                failures.len(),
                failures.join("; ")
            )
        });
        let reasons: Vec<String> = stopped.into_iter().chain(caught).collect();
        if !reasons.is_empty() {
            bail!("{}", reasons.join("; "));
        }
        found.completed = true;
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::catch_up::CatchUp;
    use super::stream::{Phase, Slice, StreamWork};
    use super::*;
    use crate::model::StreamId;

    /// A cycle about to fetch one stream's head.
    fn fetching_cycle() -> Cycle {
        Cycle {
            streams: vec![StreamWork {
                stream: StreamId(uuid::Uuid::from_u128(1)),
                seen: (0, 0),
                phase: Phase::Head,
                slice: Slice::None,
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
