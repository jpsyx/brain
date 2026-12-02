//! Blob uploads (design D11, plan unit M2.5): small blobs go in batches in
//! the small slot, each large blob alone in the large slot, so one never
//! waits for the other. A blob that is neither staged nor recoverable from
//! its workspace file is lost: its revision waits and the rest proceed.
//!
//! The scan for blobs to upload resumes where the last one stopped and
//! examines at most [`SCAN_LIMIT`] blobs per step, so its cost follows what
//! it starts, not the size of the outbox. Once it has gone all the way round
//! without starting anything, it rests until a job ends, a local revision is
//! recorded, or a blob's retry time comes.
//!
//! During genesis (M6.2) a blob the legacy tree holds is copied server-side
//! instead, alone in the small or large slot by its size. A copy never joins
//! an upload batch. A finished copy counts only once genesis has checked the
//! object it wrote; a blob whose copy failed or was rejected is uploaded,
//! once a rejected copy's object is deleted.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

use super::available::available;
use super::place::known;
use crate::config::Paths;
use crate::engine::Ctx;
use crate::genesis::Source;
use crate::layout;
use crate::ledger::Route;
use crate::model::{Digest, Target, Value};
use crate::remote::{JobId, PutMode};
use crate::testing::CrashPoint;
use crate::transfer::{Poll, Slot, fits_batch};

/// The scan examines at most this many outbox blobs per step.
const SCAN_LIMIT: usize = 1_000;

/// What one blob job moves: a batch of uploads, one large upload, or one
/// blob copied from the legacy tree.
enum Moving {
    Batch(Vec<Digest>),
    Upload(Digest),
    Copy(Digest, Source),
}

impl Moving {
    fn digests(&self) -> &[Digest] {
        match self {
            Self::Batch(digests) => digests,
            Self::Upload(digest) | Self::Copy(digest, _) => std::slice::from_ref(digest),
        }
    }

    const fn route(&self) -> Route {
        match self {
            Self::Batch(_) | Self::Upload(_) => Route::Uploaded,
            Self::Copy(_, source) => source.route,
        }
    }
}

/// The publish pump's blob jobs and where its scan of the outbox stands.
#[derive(Default)]
pub(super) struct Uploads {
    small: Option<(JobId, Moving)>,
    large: Option<(JobId, Moving)>,
    /// Outbox blobs that are neither remote, nor staged, nor recoverable,
    /// as the scan last found them, less those the remote holds since.
    lost: BTreeSet<Digest>,
    /// How many times `lost` changed: placement counts `deferred` from it.
    lost_changes: u64,
    /// The next blob to examine: an outbox `ord`, and how many of that
    /// revision's blobs were examined already.
    cursor: (u64, usize),
    /// Where the current round without a start began, and whether the
    /// cursor has wrapped past the outbox's end since.
    since: u64,
    wrapped: bool,
    /// The earliest retry time of a blob this round skipped.
    retry_at: Option<i64>,
    /// A full round started nothing: the `next_ord` and retry time it saw.
    rest: Option<(u64, Option<i64>)>,
}

/// One blob a revision in the outbox refers to.
struct Pending {
    target: Target,
    digest: Digest,
    len: u64,
}

impl Uploads {
    pub fn in_flight(&self) -> usize {
        usize::from(self.small.is_some()) + usize::from(self.large.is_some())
    }

    pub const fn lost(&self) -> &BTreeSet<Digest> {
        &self.lost
    }

    pub const fn lost_changes(&self) -> u64 {
        self.lost_changes
    }

    /// Records the blobs finished jobs made remote. A failed job's blobs wait
    /// before they are tried again, and a failed copy's blob is uploaded; a
    /// lost job's are tried at once. Then forgets every lost blob the remote
    /// holds now, whatever put it there.
    pub fn harvest(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        for large in [false, true] {
            let slot = if large {
                &mut self.large
            } else {
                &mut self.small
            };
            let Some((job, moving)) = slot.take() else {
                continue;
            };
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => *slot = Some((job, moving)),
                Poll::Done => {
                    if checked(ctx, &moving)? {
                        done(ctx, &moving)?;
                    }
                }
                Poll::Failed(_) => match moving {
                    Moving::Copy(digest, _) => ctx.genesis.copy_failed(digest),
                    moving => {
                        let keys: Vec<String> =
                            moving.digests().iter().map(layout::object).collect();
                        let now = ctx.clock.now_ms();
                        ctx.transfers.failed(keys.iter().map(String::as_str), now);
                    }
                },
                Poll::Lost => {}
            }
            if slot.is_none() {
                self.wake();
            }
        }
        self.forget_remote(ctx)
    }

    /// Drops from `lost` every blob the ledger knows remote: one a job just
    /// finished, or one that got there another way while the scan rests and
    /// would not look at it again, such as a download of the same content
    /// or a repair (M7.6 B4). Costs one ledger read per lost blob.
    fn forget_remote(&mut self, ctx: &Ctx<'_>) -> anyhow::Result<()> {
        let mut remote = Vec::new();
        for digest in &self.lost {
            if ctx.ledger.blob(*digest)?.is_some_and(|blob| blob.remote) {
                remote.push(*digest);
            }
        }
        for digest in remote {
            self.set_lost(digest, false);
        }
        Ok(())
    }

    /// Records whether `digest` is lost. Every change to `lost` goes through
    /// here and is counted, so placement runs again to count `deferred`
    /// from the new set (M7.6 B5).
    fn set_lost(&mut self, digest: Digest, lost: bool) {
        let changed = if lost {
            self.lost.insert(digest)
        } else {
            self.lost.remove(&digest)
        };
        self.lost_changes += u64::from(changed);
    }

    /// Starts the next small batch and the next large blob the scan finds,
    /// when their slots are free.
    pub fn start(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        let mut want_small = self.small.is_none();
        let mut want_large = self.large.is_none();
        if !want_small && !want_large {
            return Ok(());
        }
        let now = ctx.clock.now_ms();
        let next_ord = ctx.ledger.next_ord()?;
        if let Some((rested_ord, until)) = self.rest {
            if rested_ord == next_ord && until.is_none_or(|until| now < until) {
                return Ok(());
            }
            self.wake();
        }
        let mut small: Vec<Pending> = Vec::new();
        let mut small_bytes = 0_u64;
        let mut small_copy: Option<(Pending, Source)> = None;
        let mut large: Option<(Pending, Option<Source>)> = None;
        let mut examined = 0;
        'scan: while examined < SCAN_LIMIT && (want_small || want_large) {
            let (ord, skip) = self.cursor;
            let row = match ctx.ledger.outbox_from(ord)? {
                Some(row) if !(self.wrapped && row.ord >= self.since) => row,
                None if !self.wrapped => {
                    self.cursor = (0, 0);
                    self.wrapped = true;
                    continue;
                }
                // All the way round without a start.
                _ => {
                    self.rest = Some((next_ord, self.retry_at));
                    break;
                }
            };
            let skip = if row.ord == ord { skip } else { 0 };
            let blobs = pending(&known(ctx, row.rev)?.mutations);
            for (index, blob) in blobs.into_iter().enumerate().skip(skip) {
                if examined >= SCAN_LIMIT || !(want_small || want_large) {
                    self.cursor = (row.ord, index);
                    break 'scan;
                }
                examined += 1;
                if let Some(count) = &ctx.hooks.blobs_examined {
                    count.fetch_add(1, Ordering::SeqCst);
                }
                let digest = blob.digest;
                if self.running(digest) || ctx.ledger.blob(digest)?.is_some_and(|b| b.remote) {
                    continue;
                }
                if let Some(source) = ctx.genesis.source(ctx.ledger, digest, blob.len)? {
                    self.set_lost(digest, false);
                    if ctx.transfers.is_large(blob.len) {
                        if want_large && large.is_none() {
                            large = Some((blob, Some(source)));
                            want_large = false;
                        }
                    } else if want_small && small.is_empty() {
                        small_copy = Some((blob, source));
                        want_small = false;
                    }
                    continue;
                }
                if !available(ctx, digest)? {
                    self.set_lost(digest, true);
                    continue;
                }
                if !ctx.genesis.clean(ctx.remote, digest) {
                    continue;
                }
                self.set_lost(digest, false);
                let key = layout::object(&digest);
                if !ctx.transfers.may_start(&key, now) {
                    if let Some(at) = ctx.transfers.retry_at(&key) {
                        self.retry_at = Some(self.retry_at.map_or(at, |known| known.min(at)));
                    }
                    continue;
                }
                if ctx.transfers.is_large(blob.len) {
                    if want_large && large.is_none() {
                        large = Some((blob, None));
                        want_large = false;
                    }
                } else if want_small {
                    if fits_batch(small.len(), small_bytes, blob.len) {
                        small_bytes += blob.len;
                        small.push(blob);
                    } else {
                        want_small = false;
                    }
                }
            }
            self.cursor = (row.ord + 1, 0);
        }
        // The scan has moved past what it picked. A start that fails is the
        // step's error, and the next round must see those blobs again (M4.2).
        let started = match small_copy {
            Some((blob, source)) => self.start_copy(ctx, Slot::SmallUp, &blob, &source),
            None => self.start_small(ctx, &small),
        }
        .and_then(|small| Ok(self.start_large(ctx, large)? || small));
        if !matches!(started, Ok(false)) {
            self.wake();
        }
        started.map(drop)
    }

    fn start_small(&mut self, ctx: &mut Ctx<'_>, batch: &[Pending]) -> anyhow::Result<bool> {
        if self.small.is_some() || batch.is_empty() {
            return Ok(false);
        }
        let paths = ctx.paths;
        let label = match batch {
            [one] => label(&one.target),
            many => format!("{} files", many.len()),
        };
        let total = batch.iter().map(|blob| blob.len).sum();
        let names: Vec<String> = batch
            .iter()
            .map(|blob| Paths::object_name(&blob.digest))
            .collect();
        let started =
            ctx.transfers
                .start(ctx.remote, Slot::SmallUp, label, Some(total), |remote| {
                    remote.start_put_objects(&paths.objects, &names)
                })?;
        if let Some(job) = started {
            let digests = batch.iter().map(|blob| blob.digest).collect();
            self.small = Some((job, Moving::Batch(digests)));
        }
        Ok(started.is_some())
    }

    /// Starts copying `blob` from the legacy tree in `slot`.
    fn start_copy(
        &mut self,
        ctx: &mut Ctx<'_>,
        slot: Slot,
        blob: &Pending,
        source: &Source,
    ) -> anyhow::Result<bool> {
        let digest = blob.digest;
        let started = ctx.transfers.start(
            ctx.remote,
            slot,
            label(&blob.target),
            Some(blob.len),
            |remote| remote.start_copy_from_legacy(&source.from, &layout::object(&digest)),
        )?;
        if let Some(job) = started {
            let moving = Some((job, Moving::Copy(digest, source.clone())));
            if slot == Slot::LargeUp {
                self.large = moving;
            } else {
                self.small = moving;
            }
        }
        Ok(started.is_some())
    }

    fn start_large(
        &mut self,
        ctx: &mut Ctx<'_>,
        pick: Option<(Pending, Option<Source>)>,
    ) -> anyhow::Result<bool> {
        let Some((blob, source)) = pick.filter(|_| self.large.is_none()) else {
            return Ok(false);
        };
        if let Some(source) = source {
            return self.start_copy(ctx, Slot::LargeUp, &blob, &source);
        }
        let paths = ctx.paths;
        let digest = blob.digest;
        let started = ctx.transfers.start(
            ctx.remote,
            Slot::LargeUp,
            label(&blob.target),
            Some(blob.len),
            |remote| {
                remote.start_put(
                    &paths.staged(&digest),
                    &layout::object(&digest),
                    PutMode::Immutable,
                )
            },
        )?;
        if let Some(job) = started {
            self.large = Some((job, Moving::Upload(digest)));
        }
        Ok(started.is_some())
    }

    /// Something changed: the scan runs again, and a new round begins at
    /// the start of the current revision, so a round sees every blob.
    fn wake(&mut self) {
        self.rest = None;
        self.cursor.1 = 0;
        self.since = self.cursor.0;
        self.wrapped = false;
        self.retry_at = None;
    }

    fn running(&self, digest: Digest) -> bool {
        [&self.small, &self.large].into_iter().any(|slot| {
            slot.as_ref()
                .is_some_and(|(_, moving)| moving.digests().contains(&digest))
        })
    }
}

/// True unless `moving` is a copy whose object genesis rejected.
fn checked(ctx: &mut Ctx<'_>, moving: &Moving) -> anyhow::Result<bool> {
    let Moving::Copy(digest, source) = moving else {
        return Ok(true);
    };
    let len = ctx.ledger.blob(*digest)?.map_or(0, |blob| blob.len);
    ctx.genesis
        .check_copy(ctx.ledger, ctx.remote, *digest, len, source)
}

/// A finished blob job: its blobs are remote, and genesis counts them.
fn done(ctx: &mut Ctx<'_>, moving: &Moving) -> anyhow::Result<()> {
    ctx.hooks.crash(CrashPoint::AfterBlobPut)?;
    let digests = moving.digests();
    ctx.ledger.mark_remote(digests)?;
    let keys: Vec<String> = digests.iter().map(layout::object).collect();
    ctx.transfers.succeeded(keys.iter().map(String::as_str));
    let route = moving.route();
    let mut bytes = 0;
    for digest in digests {
        bytes += ctx.ledger.blob(*digest)?.map_or(0, |blob| blob.len);
    }
    ctx.genesis
        .tally(ctx.ledger, route, digests.len() as u64, bytes)
}

/// The blobs of a revision's mutations, in order.
fn pending(mutations: &[crate::model::Mutation]) -> Vec<Pending> {
    mutations
        .iter()
        .filter_map(|mutation| match mutation.value {
            Value::Blob { sha256, len } => Some(Pending {
                target: mutation.target.clone(),
                digest: sha256,
                len,
            }),
            _ => None,
        })
        .collect()
}

/// What a transfer of a target's content is called in progress reports.
fn label(target: &Target) -> String {
    match target {
        Target::File(path) => path.as_str().to_owned(),
        other => other.key(),
    }
}
