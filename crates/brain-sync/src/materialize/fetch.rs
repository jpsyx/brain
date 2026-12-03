//! Downloads of winners' blobs (plan units M2.5 and M2.6, M2 review): small
//! blobs in batches in the small download slot, at most 500 blobs or 16 MiB
//! per batch, each large blob alone in the large slot. A pump collects the
//! blobs it wants with [`Fetcher::take`] and starts them together.
//!
//! Every delivered file is verified against its digest before it is staged.
//! A download that does not match is deleted and waits before it is tried
//! again; after [`MAX_MISMATCHES`] in a row the blob is parked until the next
//! discover cycle a poll or a request starts. A blob a batch did not deliver
//! is parked when the remote lacks it, and otherwise waits like a failed
//! download.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;

use crate::capture::{hash_file, place};
use crate::config::Paths;
use crate::engine::Ctx;
use crate::layout;
use crate::ledger::Blob;
use crate::model::{Digest, RelPath};
use crate::publish::remove_if_present;
use crate::remote::JobId;
use crate::testing::{CrashPoint, Crashed};
use crate::transfer::{Poll, Slot, fits_batch};

/// A blob spoiled this many times in a row is parked.
const MAX_MISMATCHES: u32 = 3;

/// One blob a pump wants downloaded.
struct Wanted {
    digest: Digest,
    len: u64,
    path: RelPath,
}

/// The materialize pump's downloads.
#[derive(Default)]
pub(super) struct Fetcher {
    small: Option<(JobId, Vec<Digest>)>,
    large: Option<(JobId, Digest)>,
    /// The small batch and the large blob this pump collected.
    batch: Vec<Wanted>,
    batch_bytes: u64,
    next_large: Option<Wanted>,
    /// Blobs that will not download until a poll or a request starts a
    /// discover cycle, and why.
    parked: BTreeMap<Digest, String>,
    /// Spoiled downloads of each blob in a row.
    mismatches: BTreeMap<Digest, u32>,
}

impl Fetcher {
    /// No download runs.
    pub const fn idle(&self) -> bool {
        self.small.is_none() && self.large.is_none()
    }

    /// A discover cycle a poll or a request started: parked blobs are tried
    /// again.
    pub fn unpark(&mut self) {
        self.parked.clear();
    }

    pub fn parked(&self, digest: &Digest) -> Option<&String> {
        self.parked.get(digest)
    }

    /// True while a running or collected download carries `digest`.
    pub fn carries(&self, digest: &Digest) -> bool {
        self.small
            .as_ref()
            .is_some_and(|(_, batch)| batch.contains(digest))
            || self.large.is_some_and(|(_, running)| running == *digest)
            || self.collected(digest)
    }

    fn collected(&self, digest: &Digest) -> bool {
        self.batch.iter().any(|wanted| wanted.digest == *digest)
            || self
                .next_large
                .as_ref()
                .is_some_and(|wanted| wanted.digest == *digest)
    }

    /// True when a download of a `len`-byte blob could still join this
    /// pump's downloads: its slot is free, the batch has room, and the blob
    /// does not wait after a failure.
    pub fn can_take(&self, ctx: &Ctx<'_>, digest: &Digest, len: u64) -> bool {
        if self.carries(digest) {
            return true;
        }
        if !ctx
            .transfers
            .may_start(&layout::object(digest), ctx.clock.now_ms())
        {
            return false;
        }
        if ctx.transfers.is_large(len) {
            self.large.is_none() && self.next_large.is_none() && ctx.transfers.free(Slot::LargeDown)
        } else {
            self.small.is_none()
                && ctx.transfers.free(Slot::SmallDown)
                && fits_batch(self.batch.len(), self.batch_bytes, len)
        }
    }

    /// Adds a blob to this pump's downloads. False when it cannot join them.
    pub fn take(&mut self, ctx: &Ctx<'_>, digest: Digest, len: u64, path: &RelPath) -> bool {
        if self.carries(&digest) {
            return true;
        }
        if !self.can_take(ctx, &digest, len) {
            return false;
        }
        let wanted = Wanted {
            digest,
            len,
            path: path.clone(),
        };
        if ctx.transfers.is_large(len) {
            self.next_large = Some(wanted);
        } else {
            self.batch_bytes += len;
            self.batch.push(wanted);
        }
        true
    }

    /// Starts the downloads this pump collected.
    pub fn start(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        let batch = std::mem::take(&mut self.batch);
        self.batch_bytes = 0;
        if let Some(wanted) = self.next_large.take() {
            let key = layout::object(&wanted.digest);
            let part = part_file(ctx.paths, &wanted.digest);
            let started = ctx.transfers.start(
                ctx.remote,
                Slot::LargeDown,
                wanted.path.as_str().to_owned(),
                Some(wanted.len),
                |remote| remote.start_get(&key, &part),
            )?;
            self.large = started.map(|job| (job, wanted.digest));
        }
        if batch.is_empty() {
            return Ok(());
        }
        let dest = batch_dir(ctx.paths);
        let names: Vec<String> = batch
            .iter()
            .map(|wanted| Paths::object_name(&wanted.digest))
            .collect();
        clear_batch(ctx.paths)?;
        let label = match batch.as_slice() {
            [one] => one.path.as_str().to_owned(),
            many => format!("{} files", many.len()),
        };
        let total = batch.iter().map(|wanted| wanted.len).sum();
        let started =
            ctx.transfers
                .start(ctx.remote, Slot::SmallDown, label, Some(total), |remote| {
                    remote.start_get_objects(&dest, &names)
                })?;
        self.small = started.map(|job| (job, batch.iter().map(|wanted| wanted.digest).collect()));
        Ok(())
    }

    /// Verifies and stages every finished download, and returns the blobs
    /// staged.
    pub fn harvest(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<Vec<Digest>> {
        let mut staged = Vec::new();
        let mut first_error = None;
        if let Some((job, digests)) = self.small.take() {
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => self.small = Some((job, digests)),
                Poll::Done | Poll::Failed(_) => {
                    let dest = batch_dir(ctx.paths);
                    for digest in digests {
                        let file = dest.join(Paths::object_name(&digest));
                        self.settle(ctx, &file, digest, &mut staged, &mut first_error)?;
                    }
                    clear_batch(ctx.paths)?;
                }
                Poll::Lost => clear_batch(ctx.paths)?,
            }
        }
        if let Some((job, digest)) = self.large.take() {
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => self.large = Some((job, digest)),
                Poll::Done | Poll::Failed(_) => {
                    let file = part_file(ctx.paths, &digest);
                    self.settle(ctx, &file, digest, &mut staged, &mut first_error)?;
                }
                Poll::Lost => remove_if_present(&part_file(ctx.paths, &digest))?,
            }
        }
        first_error.map_or(Ok(staged), Err)
    }

    /// One blob a finished job was to deliver at `file`: staged when it
    /// matches, otherwise retried later or parked.
    fn settle(
        &mut self,
        ctx: &mut Ctx<'_>,
        file: &Path,
        digest: Digest,
        staged: &mut Vec<Digest>,
        first_error: &mut Option<anyhow::Error>,
    ) -> anyhow::Result<()> {
        let now = ctx.clock.now_ms();
        let key = layout::object(&digest);
        if !file.is_file() {
            if matches!(ctx.remote.stat(&key), Ok(None)) {
                self.parked
                    .insert(digest, format!("blob {digest} is missing from the remote"));
            } else {
                ctx.transfers.failed([key.as_str()], now);
            }
            return Ok(());
        }
        match crash_then_stage(ctx, file, &digest) {
            Ok(true) => {
                ctx.transfers.succeeded([key.as_str()]);
                self.mismatches.remove(&digest);
                staged.push(digest);
            }
            Ok(false) => {
                let spoiled = self.mismatches.entry(digest).or_default();
                *spoiled += 1;
                if *spoiled >= MAX_MISMATCHES {
                    self.mismatches.remove(&digest);
                    self.parked.insert(
                        digest,
                        format!(
                            "{MAX_MISMATCHES} downloads of blob {digest} in a row did not match its digest"
                        ),
                    );
                } else {
                    ctx.transfers.failed([key.as_str()], now);
                }
            }
            Err(error) if error.is::<Crashed>() => return Err(error),
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
        Ok(())
    }
}

/// Where a large blob is downloaded.
fn part_file(paths: &Paths, digest: &Digest) -> PathBuf {
    paths.scratch.join(format!("{digest}.part"))
}

/// Where a small batch is downloaded: `<dir>/<aa>/<hex>` per blob.
fn batch_dir(paths: &Paths) -> PathBuf {
    paths.scratch.join("objects")
}

/// Removes the batch directory and what a batch left in it.
pub(crate) fn clear_batch(paths: &Paths) -> anyhow::Result<()> {
    let dir = batch_dir(paths);
    match fs::remove_dir_all(&dir) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("removing {}", dir.display()))
        }
        _ => Ok(()),
    }
}

/// [`stage`], after the test hook that crashes before it.
fn crash_then_stage(ctx: &mut Ctx<'_>, file: &Path, digest: &Digest) -> anyhow::Result<bool> {
    ctx.hooks.crash(CrashPoint::AfterBlobGet)?;
    stage(ctx, file, digest)
}

/// Verifies a delivered file and stages it. False when its bytes do not
/// match the digest: the file is deleted.
fn stage(ctx: &mut Ctx<'_>, file: &Path, digest: &Digest) -> anyhow::Result<bool> {
    let (actual, len) = hash_file(file)?;
    if actual != *digest {
        remove_if_present(file)?;
        return Ok(false);
    }
    place(ctx.paths, file, digest)?;
    ctx.ledger.put_blob(
        *digest,
        &Blob {
            len,
            staged: true,
            remote: true,
        },
    )?;
    Ok(true)
}
