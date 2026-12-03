//! The publish pump (design 4.5, plan units M1.6, M2.3 and M2.5): blobs in
//! the small and large upload slots, then the segments of a placement in
//! order, then one head after the last of them, in the control slot. Each
//! call harvests finished jobs, commits what they completed, and starts the
//! next job. It never waits for one.

mod available;
mod blobs;
pub(crate) mod head;
mod own_head;
mod place;
pub(crate) mod segment;

use std::fs;

use anyhow::Context;

use crate::engine::Ctx;
use crate::layout;
use crate::ledger::{Ledger, OwnSegment};
use crate::model::{RevisionId, StreamId, Value};
use crate::remote::{JobId, PutMode};
use crate::staging;
use crate::testing::CrashPoint;
use crate::transfer::{Poll, Slot};
pub(crate) use available::available;
use blobs::Uploads;
use head::{Head, LISTED, SegmentRef};
use own_head::OwnHead;
use place::known;

/// The local file a head is written to before upload.
const HEAD_FILE: &str = "head.json";

/// The publish pump's jobs. At most one of each runs.
#[derive(Default)]
pub(crate) struct Publisher {
    uploads: Uploads,
    segment: Option<(JobId, OwnSegment)>,
    /// The head upload, with the last sequence it makes durable.
    head: Option<(JobId, u64)>,
    /// Whether this session has checked its own remote head yet.
    own_head: OwnHead,
    /// Outbox revisions held back by a lost blob, as of the last placement.
    deferred: usize,
    /// What the last placement read, `None` before the first of the session.
    placed_with: Option<Inputs>,
}

/// What placement reads that can change while nothing is placed. Placement
/// decodes every outbox revision, so it runs again only once one of these
/// moved, never on every step that a blob upload runs (M7.6 B5).
#[derive(Clone, Copy, PartialEq, Eq)]
struct Inputs {
    /// A local revision was recorded.
    next_ord: u64,
    /// The ledger moved to a new stream, which drops its placements.
    stream: StreamId,
    /// A recorded blob reached the remote, so a revision may be ready.
    newly_remote: u64,
    /// A blob became lost or stopped being lost, so `deferred` changes.
    lost_changes: u64,
}

impl Publisher {
    pub fn in_flight(&self) -> usize {
        self.uploads.in_flight()
            + usize::from(self.segment.is_some())
            + usize::from(self.head.is_some())
            + self.own_head.in_flight()
    }

    /// Outbox revisions held back because a blob they need is lost.
    pub const fn deferred(&self) -> usize {
        self.deferred
    }

    /// Whether publishing is done for now: no job runs and the outbox holds
    /// only what the last placement deferred, with nothing that placement
    /// read changed since. A lost blob that reaches the remote later in a
    /// step, by a download of the same content, keeps the pass going until
    /// the next placement takes its revision (M7.6 B5).
    pub fn idle(&self, ledger: &Ledger) -> anyhow::Result<bool> {
        let outbox = ledger.outbox()?.len();
        Ok(self.in_flight() == 0
            && outbox == self.deferred
            && (outbox == 0 || self.placed_with == Some(self.inputs(ledger)?)))
    }

    fn inputs(&self, ledger: &Ledger) -> anyhow::Result<Inputs> {
        Ok(Inputs {
            next_ord: ledger.next_ord()?,
            stream: ledger.stream(),
            newly_remote: ledger.newly_remote(),
            lost_changes: self.uploads.lost_changes(),
        })
    }

    /// Harvests finished jobs, and when `start` is set starts the next ones.
    /// Returns how many revisions became durable.
    pub fn pump(&mut self, ctx: &mut Ctx<'_>, start: bool) -> anyhow::Result<usize> {
        self.uploads.harvest(ctx)?;
        let published = self.harvest_head(ctx)?;
        self.harvest_segment(ctx)?;
        // Polled whatever the step asks, so a listing that outlived its
        // genesis still frees the listing slot.
        let now = ctx.clock.now_ms();
        ctx.genesis
            .harvest(ctx.ledger, ctx.remote, ctx.transfers, now)?;
        if start {
            // Genesis lists the legacy tree once, in the background, and no
            // blob moves until the listing is kept.
            if ctx.genesis.unlisted() && !ctx.ledger.outbox()?.is_empty() {
                ctx.genesis.list(ctx.remote, ctx.transfers, now);
            }
            if !ctx.genesis.unlisted() {
                self.uploads.start(ctx)?;
            }
            if self.segment.is_none()
                && self.head.is_none()
                && !ctx.ledger.outbox()?.is_empty()
                && self.own_head.poll(ctx)?
                && !self.continue_placement(ctx)?
            {
                let inputs = self.inputs(ctx.ledger)?;
                if self.placed_with != Some(inputs) {
                    self.deferred = place::place(ctx, self.uploads.lost())?;
                    self.placed_with = Some(inputs);
                    self.continue_placement(ctx)?;
                }
            }
        }
        Ok(published)
    }

    fn harvest_segment(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        if let Some((job, segment)) = self.segment.take() {
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => self.segment = Some((job, segment)),
                Poll::Done => {
                    ctx.hooks.crash(CrashPoint::AfterSegmentPut)?;
                    ctx.ledger.add_own_segment(&segment)?;
                    remove_if_present(&ctx.paths.outgoing.join(segment::file_name(&segment.name)))?;
                    self.continue_placement(ctx)?;
                }
                // Rebuilt and put again by the next placement step.
                Poll::Lost => {}
                Poll::Failed(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn harvest_head(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<usize> {
        let Some((job, last_seq)) = self.head.take() else {
            return Ok(0);
        };
        match ctx.transfers.poll(ctx.remote, job) {
            Poll::Running => {
                self.head = Some((job, last_seq));
                Ok(0)
            }
            Poll::Done => {
                ctx.hooks.crash(CrashPoint::AfterHeadPut)?;
                let revs = ctx.ledger.complete_through(last_seq)?;
                unstage(ctx, &revs)?;
                remove_if_present(&ctx.paths.outgoing.join(HEAD_FILE))?;
                Ok(revs.len())
            }
            Poll::Lost => Ok(0),
            Poll::Failed(error) => Err(error),
        }
    }

    /// Uploads the first placed segment that is not durable yet, or, once
    /// every one is, the head, when the control slot is free. False when
    /// nothing is placed.
    fn continue_placement(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<bool> {
        let placed = ctx.ledger.placed_segments()?;
        if placed.is_empty() {
            return Ok(false);
        }
        if !ctx.transfers.free(Slot::ControlUp) {
            return Ok(true);
        }
        for segment in placed {
            if !ctx.ledger.has_own_segment(&segment.name)? {
                let file = place::write(ctx, &segment)?;
                let key = segment.name.clone();
                let started = ctx.transfers.start(
                    ctx.remote,
                    Slot::ControlUp,
                    key.clone(),
                    None,
                    |remote| remote.start_put(&file, &key, PutMode::Immutable),
                )?;
                self.segment = started.map(|job| (job, segment));
                return Ok(true);
            }
        }
        self.start_head(ctx)?;
        Ok(true)
    }

    /// Writes this stream's head again from `own_segments` (M5.2, repair),
    /// once the session's own-head check is done and no placement, segment
    /// or head upload is under way. True when the upload started.
    pub fn rewrite_head(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<bool> {
        if self.segment.is_some()
            || self.head.is_some()
            || !ctx.transfers.free(Slot::ControlUp)
            || !ctx.ledger.placed_segments()?.is_empty()
            || !self.own_head.poll(ctx)?
        {
            return Ok(false);
        }
        self.start_head(ctx)?;
        Ok(self.head.is_some())
    }

    /// Writes the head naming this stream's newest segments and starts its
    /// upload.
    fn start_head(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        let segments = ctx.ledger.own_segments(LISTED)?;
        let last_seq = segments.last().map_or(0, |segment| segment.last);
        let head = Head {
            stream: ctx.ledger.stream(),
            replica: ctx.ledger.replica(),
            last_seq,
            segments: segments
                .into_iter()
                .map(|segment| SegmentRef {
                    first: segment.first,
                    last: segment.last,
                    name: segment.name,
                })
                .collect(),
        };
        // Replaced by rename, never rewritten in place: an upload of the
        // previous head that is still reading its file keeps whole bytes.
        let file = ctx.paths.outgoing.join(HEAD_FILE);
        let part = ctx.paths.outgoing.join(format!("{HEAD_FILE}.part"));
        fs::write(&part, head.encode()?)
            .with_context(|| format!("writing the head {}", part.display()))?;
        fs::rename(&part, &file).with_context(|| format!("writing the head {}", file.display()))?;
        let key = layout::head(&ctx.ledger.stream());
        let started =
            ctx.transfers
                .start(ctx.remote, Slot::ControlUp, key.clone(), None, |remote| {
                    remote.start_put(&file, &key, PutMode::Overwrite)
                })?;
        self.head = started.map(|job| (job, last_seq));
        Ok(())
    }
}

/// Unlinks the staged copies of the published revisions' blobs that the
/// remote now holds.
fn unstage(ctx: &mut Ctx<'_>, revs: &[RevisionId]) -> anyhow::Result<()> {
    for rev in revs {
        for mutation in known(ctx, *rev)?.mutations {
            let Value::Blob { sha256, .. } = mutation.value else {
                continue;
            };
            if ctx
                .ledger
                .blob(sha256)?
                .is_some_and(|blob| blob.remote && blob.staged)
            {
                staging::unstage(ctx.ledger, ctx.paths, sha256)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn remove_if_present(path: &std::path::Path) -> anyhow::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("removing {}", path.display()))
        }
        _ => Ok(()),
    }
}
