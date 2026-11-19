//! The publish pump (design 4.5, plan unit M1.6): blobs, then a segment,
//! then the head. Each call harvests finished jobs, commits what they
//! completed, and starts the next job. It never waits for one.

mod blobs;
pub(crate) mod head;
mod own_head;
pub(crate) mod segment;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use anyhow::{Context, ensure};

use crate::config::Paths;
use crate::engine::Ctx;
use crate::job::finished;
use crate::layout;
use crate::ledger::{Blob, OutboxRow, OwnSegment};
use crate::model::{Digest, RevisionId, Value};
use crate::remote::{JobId, PutMode};
use head::{Head, LISTED, SegmentRef};
use own_head::OwnHead;

/// The local file a head is written to before upload.
const HEAD_FILE: &str = "head.json";

/// The publish pump's jobs. At most one of each runs.
#[derive(Default)]
pub(crate) struct Publisher {
    blobs: Option<(JobId, Vec<Digest>)>,
    segment: Option<(JobId, OwnSegment)>,
    /// The head upload, with the key of the segment it completes.
    head: Option<(JobId, String)>,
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
            {
                self.next_segment(ctx)?;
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
                self.start_head(ctx, &segment.name)?;
            } else {
                self.segment = Some((job, segment));
            }
        }
        Ok(())
    }

    fn harvest_head(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<usize> {
        let Some((job, key)) = self.head.take() else {
            return Ok(0);
        };
        if !finished(ctx.remote, job, "the head upload")? {
            self.head = Some((job, key));
            return Ok(0);
        }
        let revs = ctx.ledger.complete_segment(&key)?;
        unstage(ctx, &revs)?;
        remove_if_present(&ctx.paths.outgoing.join(segment::file_name(&key)))?;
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

    /// Resumes a placed segment, or places the leading revisions whose blobs
    /// are all remote in a new one.
    fn next_segment(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        let rows = ctx.ledger.outbox()?;
        if let Some(key) = rows.iter().find_map(|row| row.segment.clone()) {
            return self.resume(ctx, &rows, &key);
        }
        let mut by_rev: BTreeMap<RevisionId, Vec<Digest>> = BTreeMap::new();
        for (rev, digest) in ctx.ledger.outbox_blobs()? {
            by_rev.entry(rev).or_default().push(digest);
        }
        let mut chosen = Vec::new();
        let mut mutations = 0;
        self.deferred = 0;
        for (index, row) in rows.iter().enumerate() {
            let mut remote = true;
            let mut lost = false;
            for digest in by_rev.get(&row.rev).into_iter().flatten() {
                remote &= ctx.ledger.blob(*digest)?.is_some_and(|blob| blob.remote);
                lost |= self.lost.contains(digest);
            }
            if !remote {
                if lost {
                    self.deferred = rows.len() - index;
                }
                break;
            }
            let revision = known(ctx, row.rev)?;
            if !chosen.is_empty() && mutations + revision.mutations.len() > segment::MAX_MUTATIONS {
                break;
            }
            mutations += revision.mutations.len();
            chosen.push(revision);
        }
        if chosen.is_empty() {
            return Ok(());
        }
        let encoded = segment::encode(ctx.ledger.stream(), ctx.ledger.next_seq()?, &chosen)?;
        let file = ctx.paths.outgoing.join(encoded.file_name());
        fs::write(&file, &encoded.bytes)
            .with_context(|| format!("writing the segment {}", file.display()))?;
        let placed: Vec<(RevisionId, u64)> = chosen
            .iter()
            .map(|revision| revision.id)
            .zip(encoded.first..)
            .collect();
        ctx.ledger.place(&placed, &encoded.key)?;
        self.start_segment(ctx, encoded.first, encoded.last, encoded.key)
    }

    /// A segment placed before: upload it again, or only its head when the
    /// segment is already durable. The segment is rebuilt from the rows (same
    /// sequences, same bytes, same name) and the local file is rewritten when
    /// it is missing or its bytes differ.
    fn resume(&mut self, ctx: &Ctx<'_>, rows: &[OutboxRow], key: &str) -> anyhow::Result<()> {
        if ctx
            .ledger
            .own_segments(LISTED)?
            .iter()
            .any(|own| own.name == key)
        {
            return self.start_head(ctx, key);
        }
        let mut placed: Vec<(u64, RevisionId)> = rows
            .iter()
            .filter(|row| row.segment.as_deref() == Some(key))
            .map(|row| (row.seq.unwrap_or_default(), row.rev))
            .collect();
        placed.sort_unstable();
        let first = placed.first().map_or(0, |(seq, _)| *seq);
        let last = placed.last().map_or(0, |(seq, _)| *seq);
        let revisions = placed
            .iter()
            .map(|(_, rev)| known(ctx, *rev))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let encoded = segment::encode(ctx.ledger.stream(), first, &revisions)?;
        ensure!(
            encoded.key == key,
            "rebuilding {key} gave {} instead",
            encoded.key
        );
        let file = ctx.paths.outgoing.join(segment::file_name(key));
        if fs::read(&file).ok().as_deref() != Some(encoded.bytes.as_slice()) {
            fs::write(&file, &encoded.bytes)
                .with_context(|| format!("writing the segment {}", file.display()))?;
        }
        self.start_segment(ctx, first, last, key.to_owned())
    }

    fn start_segment(
        &mut self,
        ctx: &Ctx<'_>,
        first: u64,
        last: u64,
        key: String,
    ) -> anyhow::Result<()> {
        let file = ctx.paths.outgoing.join(segment::file_name(&key));
        let job = ctx.remote.start_put(&file, &key, PutMode::Immutable)?;
        self.segment = Some((
            job,
            OwnSegment {
                first,
                last,
                name: key,
            },
        ));
        Ok(())
    }

    /// Writes the head naming this stream's newest segments and starts its
    /// upload. `key` is the segment it completes.
    fn start_head(&mut self, ctx: &Ctx<'_>, key: &str) -> anyhow::Result<()> {
        let segments = ctx.ledger.own_segments(LISTED)?;
        let head = Head {
            stream: ctx.ledger.stream(),
            replica: ctx.ledger.replica(),
            last_seq: segments.last().map_or(0, |segment| segment.last),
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
        self.head = Some((job, key.to_owned()));
        Ok(())
    }
}

fn known(ctx: &Ctx<'_>, rev: RevisionId) -> anyhow::Result<crate::model::Revision> {
    ctx.ledger
        .revision(rev)?
        .with_context(|| format!("outbox revision {rev} is not in the ledger"))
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
