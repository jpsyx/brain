//! The publish pump (design 4.5, plan units M1.6 and M2.3): blobs, then
//! the segments of a placement in order, then one head after the last of
//! them. Each call harvests finished jobs, commits what they completed, and
//! starts the next job. It never waits for one.

mod blobs;
pub(crate) mod head;
mod own_head;
mod place;
pub(crate) mod segment;

use std::collections::BTreeSet;
use std::fs;

use anyhow::Context;

use crate::config::Paths;
use crate::engine::Ctx;
use crate::job::finished;
use crate::layout;
use crate::ledger::{Blob, OwnSegment};
use crate::model::{Digest, RevisionId, Value};
use crate::remote::{JobId, PutMode};
use head::{Head, LISTED, SegmentRef};
use own_head::OwnHead;
use place::known;

/// The local file a head is written to before upload.
const HEAD_FILE: &str = "head.json";

/// The publish pump's jobs. At most one of each runs.
#[derive(Default)]
pub(crate) struct Publisher {
    blobs: Option<(JobId, Vec<Digest>)>,
    segment: Option<(JobId, OwnSegment)>,
    /// The head upload, with the last sequence it makes durable.
    head: Option<(JobId, u64)>,
    /// Whether this session has checked its own remote head yet.
    own_head: OwnHead,
    /// Outbox blobs that are neither remote, nor staged, nor recoverable.
    lost: BTreeSet<Digest>,
    /// Outbox revisions held back by a lost blob, as of the last placement.
    deferred: usize,
}

impl Publisher {
    pub fn in_flight(&self) -> usize {
        usize::from(self.blobs.is_some())
            + usize::from(self.segment.is_some())
            + usize::from(self.head.is_some())
            + self.own_head.in_flight()
    }

    /// Outbox revisions held back because a blob they need is lost.
    pub const fn deferred(&self) -> usize {
        self.deferred
    }

    /// Harvests finished jobs, and when `start` is set starts the next ones.
    /// Returns how many revisions became durable.
    pub fn pump(&mut self, ctx: &mut Ctx<'_>, start: bool) -> anyhow::Result<usize> {
        self.harvest_blobs(ctx)?;
        let published = self.harvest_head(ctx)?;
        self.harvest_segment(ctx)?;
        if start {
            if self.blobs.is_none() {
                self.upload_blobs(ctx)?;
            }
            if self.segment.is_none()
                && self.head.is_none()
                && !ctx.ledger.outbox()?.is_empty()
                && self.own_head.poll(ctx)?
                && !self.continue_placement(ctx)?
            {
                self.deferred = place::place(ctx, &self.lost)?;
                self.continue_placement(ctx)?;
            }
        }
        Ok(published)
    }

    fn harvest_blobs(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        if let Some((job, digests)) = self.blobs.take() {
            if finished(ctx.remote, job, "the blob upload")? {
                ctx.ledger.mark_remote(&digests)?;
            } else {
                self.blobs = Some((job, digests));
            }
        }
        Ok(())
    }

    fn harvest_segment(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        if let Some((job, segment)) = self.segment.take() {
            if finished(ctx.remote, job, "the segment upload")? {
                ctx.ledger.add_own_segment(&segment)?;
                remove_if_present(&ctx.paths.outgoing.join(segment::file_name(&segment.name)))?;
                self.continue_placement(ctx)?;
            } else {
                self.segment = Some((job, segment));
            }
        }
        Ok(())
    }

    fn harvest_head(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<usize> {
        let Some((job, last_seq)) = self.head.take() else {
            return Ok(0);
        };
        if !finished(ctx.remote, job, "the head upload")? {
            self.head = Some((job, last_seq));
            return Ok(0);
        }
        let revs = ctx.ledger.complete_through(last_seq)?;
        unstage(ctx, &revs)?;
        remove_if_present(&ctx.paths.outgoing.join(HEAD_FILE))?;
        Ok(revs.len())
    }

    /// One batch upload of every outbox blob the remote does not hold yet.
    /// A blob that is neither staged nor recoverable is recorded as lost:
    /// its revision waits and the rest of the step runs.
    fn upload_blobs(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        let mut needed: BTreeSet<Digest> = BTreeSet::new();
        let mut lost: BTreeSet<Digest> = BTreeSet::new();
        for (_, digest) in ctx.ledger.outbox_blobs()? {
            if ctx.ledger.blob(digest)?.is_some_and(|blob| blob.remote) {
                continue;
            }
            if blobs::available(ctx, digest)? {
                needed.insert(digest);
            } else {
                lost.insert(digest);
            }
        }
        self.lost = lost;
        if needed.is_empty() {
            return Ok(());
        }
        let names: Vec<String> = needed.iter().map(Paths::object_name).collect();
        let job = ctx.remote.start_put_objects(&ctx.paths.objects, &names)?;
        self.blobs = Some((job, needed.into_iter().collect()));
        Ok(())
    }

    /// Uploads the first placed segment that is not durable yet, or, once
    /// every one is, the head. False when nothing is placed.
    fn continue_placement(&mut self, ctx: &Ctx<'_>) -> anyhow::Result<bool> {
        let placed = ctx.ledger.placed_segments()?;
        if placed.is_empty() {
            return Ok(false);
        }
        for segment in placed {
            if !ctx.ledger.has_own_segment(&segment.name)? {
                let file = place::write(ctx, &segment)?;
                let job = ctx
                    .remote
                    .start_put(&file, &segment.name, PutMode::Immutable)?;
                self.segment = Some((job, segment));
                return Ok(true);
            }
        }
        self.start_head(ctx)?;
        Ok(true)
    }

    /// Writes the head naming this stream's newest segments and starts its
    /// upload.
    fn start_head(&mut self, ctx: &Ctx<'_>) -> anyhow::Result<()> {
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
        let file = ctx.paths.outgoing.join(HEAD_FILE);
        fs::write(&file, head.encode()?)
            .with_context(|| format!("writing the head {}", file.display()))?;
        let job = ctx.remote.start_put(
            &file,
            &layout::head(&ctx.ledger.stream()),
            PutMode::Overwrite,
        )?;
        self.head = Some((job, last_seq));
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
            if let Some(blob) = ctx.ledger.blob(sha256)? {
                if blob.remote && blob.staged {
                    remove_if_present(&ctx.paths.staged(&sha256))?;
                    ctx.ledger.put_blob(
                        sha256,
                        &Blob {
                            staged: false,
                            ..blob
                        },
                    )?;
                }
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
