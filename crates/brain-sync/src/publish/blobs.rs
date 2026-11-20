//! Blob uploads (design D11, plan unit M2.5): small blobs go in batches in
//! the small slot, each large blob alone in the large slot, so one never
//! waits for the other. A blob that is neither staged nor recoverable from
//! its workspace file is lost: its revision waits and the rest proceed.

use std::collections::BTreeSet;

use crate::capture::{Staged, Stat, lstat, stage};
use crate::config::Paths;
use crate::engine::Ctx;
use crate::layout;
use crate::ledger::{Blob, OutboxBlob};
use crate::model::{Digest, Target};
use crate::remote::{JobId, PutMode};
use crate::transfer::{Poll, Slot, batch_len};

/// The publish pump's blob jobs.
#[derive(Default)]
pub(super) struct Uploads {
    small: Option<(JobId, Vec<Digest>)>,
    large: Option<(JobId, Digest)>,
    /// Outbox blobs that are neither remote, nor staged, nor recoverable,
    /// as of the last look.
    lost: BTreeSet<Digest>,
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
                    ctx.ledger.mark_remote(&digests)?;
                    ctx.transfers.succeeded(keys.iter().map(String::as_str));
                }
                Poll::Failed(_) => ctx.transfers.failed(keys.iter().map(String::as_str), now),
                Poll::Lost => {}
            }
        }
        if let Some((job, digest)) = self.large.take() {
            let key = layout::object(&digest);
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => self.large = Some((job, digest)),
                Poll::Done => {
                    ctx.ledger.mark_remote(&[digest])?;
                    ctx.transfers.succeeded([key.as_str()]);
                }
                Poll::Failed(_) => ctx.transfers.failed([key.as_str()], now),
                Poll::Lost => {}
            }
        }
        Ok(())
    }

    /// Starts the next small batch and the next large blob, in `ord` order,
    /// when their slots are free.
    pub fn start(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        if self.small.is_some() && self.large.is_some() {
            return Ok(());
        }
        let now = ctx.clock.now_ms();
        let mut seen = BTreeSet::new();
        let mut small: Vec<OutboxBlob> = Vec::new();
        let mut large: Option<OutboxBlob> = None;
        let mut lost = BTreeSet::new();
        for blob in ctx.ledger.outbox_blobs()? {
            let digest = blob.sha256;
            if !seen.insert(digest) || self.running(digest) {
                continue;
            }
            if ctx.ledger.blob(digest)?.is_some_and(|known| known.remote) {
                continue;
            }
            if !available(ctx, digest)? {
                lost.insert(digest);
                continue;
            }
            if !ctx.transfers.may_start(&layout::object(&digest), now) {
                continue;
            }
            if ctx.transfers.is_large(blob.len) {
                large.get_or_insert(blob);
            } else {
                small.push(blob);
            }
        }
        self.lost = lost;
        let paths = ctx.paths;
        if self.small.is_none() && !small.is_empty() {
            let sizes: Vec<u64> = small.iter().map(|blob| blob.len).collect();
            small.truncate(batch_len(&sizes));
            let label = match small.as_slice() {
                [one] => label(&one.target),
                many => format!("{} files", many.len()),
            };
            let total = small.iter().map(|blob| blob.len).sum();
            let names: Vec<String> = small
                .iter()
                .map(|blob| Paths::object_name(&blob.sha256))
                .collect();
            let started =
                ctx.transfers
                    .start(ctx.remote, Slot::SmallUp, label, Some(total), |remote| {
                        remote.start_put_objects(&paths.objects, &names)
                    })?;
            if let Some(job) = started {
                self.small = Some((job, small.iter().map(|blob| blob.sha256).collect()));
            }
        }
        if let Some(blob) = large.filter(|_| self.large.is_none()) {
            let digest = blob.sha256;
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
        }
        Ok(())
    }

    fn running(&self, digest: Digest) -> bool {
        self.large.is_some_and(|(_, running)| running == digest)
            || self
                .small
                .as_ref()
                .is_some_and(|(_, batch)| batch.contains(&digest))
    }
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
fn available(ctx: &mut Ctx<'_>, digest: Digest) -> anyhow::Result<bool> {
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
