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

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

use super::place::known;
use crate::capture::{Staged, Stat, lstat, stage};
use crate::config::Paths;
use crate::engine::Ctx;
use crate::layout;
use crate::ledger::Blob;
use crate::model::{Digest, Target, Value};
use crate::remote::{JobId, PutMode};
use crate::testing::CrashPoint;
use crate::transfer::{Poll, Slot, fits_batch};

/// The scan examines at most this many outbox blobs per step.
const SCAN_LIMIT: usize = 1_000;

/// The publish pump's blob jobs and where its scan of the outbox stands.
#[derive(Default)]
pub(super) struct Uploads {
    small: Option<(JobId, Vec<Digest>)>,
    large: Option<(JobId, Digest)>,
    /// Outbox blobs that are neither remote, nor staged, nor recoverable,
    /// as the scan last found them.
    lost: BTreeSet<Digest>,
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

    /// Records the blobs finished jobs made remote. A failed job's blobs wait
    /// before they are tried again; a lost job's are tried at once.
    pub fn harvest(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        let now = ctx.clock.now_ms();
        if let Some((job, digests)) = self.small.take() {
            let keys: Vec<String> = digests.iter().map(layout::object).collect();
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => self.small = Some((job, digests)),
                Poll::Done => {
                    ctx.hooks.crash(CrashPoint::AfterBlobPut)?;
                    ctx.ledger.mark_remote(&digests)?;
                    ctx.transfers.succeeded(keys.iter().map(String::as_str));
                }
                Poll::Failed(_) => ctx.transfers.failed(keys.iter().map(String::as_str), now),
                Poll::Lost => {}
            }
            if self.small.is_none() {
                self.wake();
            }
        }
        if let Some((job, digest)) = self.large.take() {
            let key = layout::object(&digest);
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => self.large = Some((job, digest)),
                Poll::Done => {
                    ctx.hooks.crash(CrashPoint::AfterBlobPut)?;
                    ctx.ledger.mark_remote(&[digest])?;
                    ctx.transfers.succeeded([key.as_str()]);
                }
                Poll::Failed(_) => ctx.transfers.failed([key.as_str()], now),
                Poll::Lost => {}
            }
            if self.large.is_none() {
                self.wake();
            }
        }
        Ok(())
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
        let mut large: Option<Pending> = None;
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
                if !available(ctx, digest)? {
                    self.lost.insert(digest);
                    continue;
                }
                self.lost.remove(&digest);
                let key = layout::object(&digest);
                if !ctx.transfers.may_start(&key, now) {
                    if let Some(at) = ctx.transfers.retry_at(&key) {
                        self.retry_at = Some(self.retry_at.map_or(at, |known| known.min(at)));
                    }
                    continue;
                }
                if ctx.transfers.is_large(blob.len) {
                    if want_large && large.is_none() {
                        large = Some(blob);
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
        let started = self
            .start_small(ctx, &small)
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
            self.small = Some((job, batch.iter().map(|blob| blob.digest).collect()));
        }
        Ok(started.is_some())
    }

    fn start_large(&mut self, ctx: &mut Ctx<'_>, blob: Option<Pending>) -> anyhow::Result<bool> {
        let Some(blob) = blob.filter(|_| self.large.is_none()) else {
            return Ok(false);
        };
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
            self.large = Some((job, digest));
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
        self.large.is_some_and(|(_, running)| running == digest)
            || self
                .small
                .as_ref()
                .is_some_and(|(_, batch)| batch.contains(&digest))
    }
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

/// True when a staged copy of `digest` exists, staging it again from a
/// workspace file whose entry still has that digest and whose stat still
/// matches when the copy was lost.
pub(crate) fn available(ctx: &mut Ctx<'_>, digest: Digest) -> anyhow::Result<bool> {
    let blob = ctx.ledger.blob(digest)?;
    if blob.is_some_and(|blob| blob.staged) && ctx.paths.staged(&digest).is_file() {
        return Ok(true);
    }
    for (path, entry) in ctx.ledger.entries_with(digest)? {
        let full = path.under(&ctx.paths.root);
        let Ok(Some(meta)) = lstat(&full) else {
            continue;
        };
        if !meta.is_file() || !Stat::of(&meta).matches(&entry) {
            continue;
        }
        if let Staged::Done(staged, len) = stage(ctx.paths, &full, &meta, None)? {
            if staged == digest {
                ctx.ledger.put_blob(
                    digest,
                    &Blob {
                        len,
                        staged: true,
                        remote: blob.is_some_and(|blob| blob.remote),
                    },
                )?;
                return Ok(true);
            }
        }
    }
    Ok(false)
}
