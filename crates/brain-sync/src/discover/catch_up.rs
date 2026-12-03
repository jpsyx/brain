//! A lagging stream caught up beside the discover cycle (M7.6 B9; replaces
//! the listing inside the cycle of M7.5, final review I4).
//!
//! When a head does not list the segments back to the cursor (a new reader,
//! or one more than 64 publishes behind), the cycle hands its stream over to
//! a catch-up: the head is not consumed and no row is written. The catch-up
//! lists the stream's log by a job in the listing slot, never by a direct
//! call: on a long history a listing takes long and its reply is large. It
//! takes the slot in first-come turns with the other catch-ups, a genesis
//! and repair (M7.6 B11), and a dropped catch-up leaves the queue. No step
//! waits for it. Its names are read back one at a time into a bounded
//! window (`cover::Window`, M7.6 B10): only those that can cover the gap are
//! kept, and at most `CATCH_UP_WINDOW` of them, the smallest by sequence. A
//! window that had to drop names keeps every segment it kept but the last.
//! Once ready, its segments are fetched and inserted by a cycle, as a head's
//! are, and then the head is fetched again with the new cursor, which hands
//! the stream over again when the window did not reach the head. After
//! first contact a cycle takes at most `CATCH_UP_SLICE` of them from the
//! front and the catch-up keeps the rest, so the engine starts the next
//! slice's cycle on the next step and no cycle runs for hours; before it the
//! cycle takes them all.
//!
//! A listing that fails, or whose names cannot be read, waits the retry
//! delay of a failed transfer; a lost one runs again at once. Waiting for
//! the listing slot or a retry delay is never an error. The rest depends on
//! first contact:
//!
//! - Before it, the cycle waits for every handed-over stream (C16) and takes
//!   a ready catch-up's segments in the same cycle. A failure is the step's
//!   error, once, and the catch-up waits to list again.
//! - After it, the cycle completes without the stream, so polls and other
//!   streams' changes never wait on a listing; a ready catch-up joins a
//!   later cycle. A failure drops the catch-up and is reported once, with
//!   the end of a cycle (`failures`); a slice whose stream fails or cannot
//!   be read drops it too, and one that fails makes the stream wait like a
//!   failed listing. The head stays unconsumed, so a later cycle hands the
//!   stream over again from the durable cursor, and one whose stream still
//!   waits after a failure then is failed for that cycle instead. A
//!   catch-up or a slice that finds the stream unreadable makes it wait the
//!   same way, and a cycle meanwhile marks it unreadable again without
//!   listing its log (whole-spec review I-A).

use std::collections::{BTreeMap, VecDeque};
use std::mem;
use std::sync::atomic::Ordering;

use super::cover::{CATCH_UP_WINDOW, Pick, Window};
use super::failures::{Failures, Wait};
use super::stream::{Fetch, HandOver, Phase, Then, fetches};
use crate::engine::Ctx;
use crate::ledger::PendingKind;
use crate::model::StreamId;
use crate::remote::{JobId, RemoteError};
use crate::transfer::{Poll, Slot, Transfers};

/// After first contact a cycle applies at most this many of a catch-up's
/// segments, taken from the front (M7.6 B9).
pub(crate) const CATCH_UP_SLICE: usize = 16;

/// One lagging stream's catch-up: the segments from `cursor + 1` to
/// `last_seq`, picked from a listing of its log.
pub(super) struct CatchUp {
    cursor: u64,
    last_seq: u64,
    state: CatchUpState,
}

enum CatchUpState {
    /// Waits for the listing slot or its retry delay.
    Queued,
    /// `start_list_names("logs/<stream>")` runs.
    Listing(JobId),
    /// The segments picked from `cursor + 1`, in sequence order: the whole
    /// gap, or the front of it when the window dropped names.
    Ready(VecDeque<Fetch>),
}

impl CatchUp {
    pub(super) const fn queued(cursor: u64, last_seq: u64) -> Self {
        Self {
            cursor,
            last_seq,
            state: CatchUpState::Queued,
        }
    }

    pub(super) const fn ready(&self) -> bool {
        matches!(self.state, CatchUpState::Ready(_))
    }

    pub(super) const fn listing(&self) -> bool {
        matches!(self.state, CatchUpState::Listing(_))
    }
}

/// The listing's label in progress reports, and its key for retries and
/// for the listing slot's turns.
pub(super) fn label(stream: StreamId) -> String {
    format!("the listing of logs/{stream}/")
}

/// Drops `stream`'s catch-up, which leaves the listing slot's queue.
pub(super) fn remove(
    catch_ups: &mut BTreeMap<StreamId, CatchUp>,
    transfers: &mut Transfers,
    stream: StreamId,
) {
    catch_ups.remove(&stream);
    transfers.leave(Slot::Listing, &label(stream));
}

/// Hands `stream` to a catch-up and returns its phase in the cycle. After
/// first contact a stream that still waits after a failed catch-up, or
/// whose listing still waits out its retry delay, is failed for the cycle
/// instead, so a listing that keeps failing backs off the poll; one that
/// still waits after its catch-up found it unreadable is unreadable for the
/// cycle, with the same reason, and its log is not listed again yet. A
/// cycle the engine started by itself for a slice (not `requested`) skips a
/// stream that waits after a failure instead of failing it: such a cycle is
/// never `checked`, so failing it again would only report the same failure
/// on every slice (whole-spec review minor 2).
pub(super) fn hand_over(
    catch_ups: &mut BTreeMap<StreamId, CatchUp>,
    failures: &Failures,
    ctx: &Ctx<'_>,
    (contacted, requested): (bool, bool),
    stream: StreamId,
    (cursor, last_seq): HandOver,
) -> Phase {
    let label = label(stream);
    let now = ctx.clock.now_ms();
    let waits = |why: String| {
        if requested {
            Phase::Failed(why)
        } else {
            Phase::Deferred
        }
    };
    match failures.waits(stream, now).filter(|_| contacted) {
        Some(Wait::Unreadable(why)) => return Phase::Unreadable(why.to_owned()),
        Some(Wait::Failed) => {
            return waits("its catch-up waits to be tried again after it failed".to_owned());
        }
        None => {}
    }
    if contacted && !ctx.transfers.may_start(&label, now) {
        return waits(format!("{label} waits to be tried again after it failed"));
    }
    catch_ups.insert(stream, CatchUp::queued(cursor, last_seq));
    Phase::Deferred
}

/// Takes at most `slice` of a ready catch-up's segments from the front, or
/// all of them when `slice` is `None`, with what follows them: `Then::Head`
/// when none remain and the catch-up is removed, `Then::Deferred` when it
/// keeps the rest for a later cycle.
pub(super) fn take_ready(
    catch_ups: &mut BTreeMap<StreamId, CatchUp>,
    transfers: &mut Transfers,
    stream: StreamId,
    slice: Option<usize>,
) -> Option<(VecDeque<Fetch>, Then)> {
    let catch_up = catch_ups.get_mut(&stream)?;
    let CatchUpState::Ready(fetches) = &mut catch_up.state else {
        return None;
    };
    // A slice of none would never end its stream's phase.
    if let Some(slice) = slice.map(|slice| slice.max(1)) {
        if slice < fetches.len() {
            let rest = fetches.split_off(slice);
            return Some((mem::replace(fetches, rest), Then::Deferred));
        }
    }
    let fetches = mem::take(fetches);
    remove(catch_ups, transfers, stream);
    Some((fetches, Then::Head))
}

/// Polls the running listing and keeps what it found, then queues every
/// waiting catch-up for the listing slot and starts the one whose turn it is
/// (M7.6 B11). Returns a listing failure to report as the step's error,
/// which happens only before first contact; after it a failure is kept in
/// `failures` until a cycle's end reports it.
pub(super) fn pump(
    catch_ups: &mut BTreeMap<StreamId, CatchUp>,
    failures: &mut Failures,
    ctx: &mut Ctx<'_>,
    contacted: bool,
) -> anyhow::Result<Option<String>> {
    let mut report = None;
    let running = catch_ups
        .iter()
        .find_map(|(stream, catch_up)| match catch_up.state {
            CatchUpState::Listing(job) => Some((*stream, job)),
            CatchUpState::Queued | CatchUpState::Ready(_) => None,
        });
    if let Some((stream, job)) = running {
        if let Some(why) = harvest(catch_ups, failures, ctx, stream, job)? {
            report = failed(catch_ups, failures, ctx, contacted, stream, why);
        }
    }
    let queued = |catch_up: &CatchUp| matches!(catch_up.state, CatchUpState::Queued);
    for (stream, _) in catch_ups.iter().filter(|(_, catch_up)| queued(catch_up)) {
        ctx.transfers.queue(Slot::Listing, &label(*stream));
    }
    let now = ctx.clock.now_ms();
    let next = catch_ups
        .iter()
        .find(|(stream, catch_up)| {
            queued(catch_up) && ctx.transfers.turn(Slot::Listing, &label(**stream), now)
        })
        .map(|(stream, _)| *stream);
    let Some(stream) = next else {
        return Ok(report);
    };
    let prefix = format!("logs/{stream}");
    let started = ctx
        .transfers
        .start(ctx.remote, Slot::Listing, label(stream), None, |remote| {
            remote.start_list_names(&prefix)
        });
    match started {
        Ok(Some(job)) => {
            if let Some(catch_up) = catch_ups.get_mut(&stream) {
                catch_up.state = CatchUpState::Listing(job);
            }
        }
        // The slot was free a moment ago.
        Ok(None) => {}
        Err(error) => {
            let why = failed(
                catch_ups,
                failures,
                ctx,
                contacted,
                stream,
                format!("{error:#}"),
            );
            report = report.or(why);
        }
    }
    Ok(report)
}

/// Polls `stream`'s running listing. A finished one becomes ready, or, when
/// its window's segments do not run from the cursor without a gap or an
/// overlap, writes the stream's unreadable row, makes the stream wait before
/// it is listed again (whole-spec review I-A) and is dropped. It keeps the
/// stream's failures: only a slice inserted in full or a consumed head
/// forgets them (slice review A1). Returns why the listing failed, if it did.
fn harvest(
    catch_ups: &mut BTreeMap<StreamId, CatchUp>,
    failures: &mut Failures,
    ctx: &mut Ctx<'_>,
    stream: StreamId,
    job: JobId,
) -> anyhow::Result<Option<String>> {
    let Some(catch_up) = catch_ups.get_mut(&stream) else {
        return Ok(None);
    };
    match ctx.transfers.poll(ctx.remote, job) {
        Poll::Running => {}
        // Listed again by the caller.
        Poll::Lost => catch_up.state = CatchUpState::Queued,
        Poll::Failed(error) => return Ok(Some(format!("{error:#}"))),
        Poll::Done => {
            let pick = match listed(ctx, job, catch_up.cursor, catch_up.last_seq) {
                Ok(pick) => pick,
                Err(error) => return Ok(Some(format!("reading {}: {error}", label(stream)))),
            };
            ctx.transfers.succeeded([label(stream).as_str()]);
            if let Some(pick) = pick {
                catch_up.state = CatchUpState::Ready(fetches(pick.segments));
                return Ok(None);
            }
            let why = format!(
                "no segments cover sequences {} to {}",
                catch_up.cursor + 1,
                catch_up.last_seq
            );
            remove(catch_ups, ctx.transfers, stream);
            let now = ctx.clock.now_ms();
            ctx.ledger.set_pending(
                &stream.to_string(),
                PendingKind::UnreadableRevision,
                &why,
                now,
            )?;
            failures.unreadable(stream, why, now);
        }
    }
    Ok(None)
}

/// Reads the finished listing's names through a window, and picks the
/// segments to fetch: `None` when they do not cover the gap from the cursor.
fn listed(
    ctx: &Ctx<'_>,
    job: JobId,
    cursor: u64,
    last_seq: u64,
) -> Result<Option<Pick>, RemoteError> {
    let capacity = ctx.hooks.catch_up_window.unwrap_or(CATCH_UP_WINDOW);
    let mut window = Window::new(cursor, last_seq, capacity);
    ctx.remote
        .listed_names(job, &mut |name| window.offer(name))?;
    if let Some(kept) = &ctx.hooks.listing_kept {
        kept.fetch_max(window.kept(), Ordering::Relaxed);
    }
    Ok(window.choose())
}

/// `stream`'s listing failed: it waits the retry delay. After first contact
/// the catch-up is dropped and its failure is kept until a cycle's end
/// reports it with every other stream's; before it the catch-up waits to
/// list again and the reason is returned to report.
fn failed(
    catch_ups: &mut BTreeMap<StreamId, CatchUp>,
    failures: &mut Failures,
    ctx: &mut Ctx<'_>,
    contacted: bool,
    stream: StreamId,
    why: String,
) -> Option<String> {
    let now = ctx.clock.now_ms();
    ctx.transfers.failed([label(stream).as_str()], now);
    if contacted {
        remove(catch_ups, ctx.transfers, stream);
        failures.record(stream, why, now);
        None
    } else {
        if let Some(catch_up) = catch_ups.get_mut(&stream) {
            catch_up.state = CatchUpState::Queued;
        }
        Some(why)
    }
}
