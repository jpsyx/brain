//! The remote consistency check `brain sync repair` asks for (plan unit
//! M5.2, design 4.10).
//!
//! It runs after the reconcile capture of the pass that serves the request,
//! as a state machine the engine pumps once per step. Each pump makes at
//! most one direct remote call, so the runner loop never stalls on it:
//!
//! 1. For each stream under `heads/`: list `logs/<stream>` and check that its
//!    segments cover sequences 1 to the last one this Mac knows (the cursor
//!    for another stream, the last durable segment for its own).
//! 2. Compare this stream's head with `own_segments`, and write it again when
//!    it is missing or behind.
//! 3. For each current winner with a blob value: check its object exists,
//!    listing `objects/<aa>` once per prefix. A missing object whose bytes are
//!    on this Mac is staged and uploaded again; any other is reported.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::engine::Ctx;
use crate::layout;
use crate::ledger::Blob;
use crate::model::{Digest, StreamId, Target, Value};
use crate::publish::{Publisher, available, head::Head, remove_if_present};
use crate::register::winner;
use crate::remote::{JobId, PutMode};
use crate::staging;
use crate::transfer::{Poll, Slot};

/// The file this stream's head is fetched to for the comparison.
const HEAD_FILE: &str = "repair-head.json";

/// What a repair found and did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepairReport {
    /// Streams whose segments were listed.
    pub streams: usize,
    /// Sequences missing from a stream: `stream <id>: <first> to <last>`.
    pub gaps: Vec<String>,
    /// This stream's head was written again.
    pub head_rewritten: bool,
    /// Current files whose object was checked.
    pub objects: usize,
    /// Paths whose missing object was uploaded again from this Mac.
    pub reuploaded: Vec<String>,
    /// Paths whose object is missing and whose bytes this Mac does not have.
    pub missing: Vec<String>,
}

/// One blob a current winner needs: its digest, length and path.
type Wanted = (Digest, u64, String);

enum Stage {
    Heads,
    Streams(VecDeque<(StreamId, u64)>),
    OwnHead,
    Fetching(JobId),
    Rewrite,
    Rewriting,
    Listing,
    Objects,
}

/// A repair in progress.
pub(crate) struct Repair {
    stage: Stage,
    report: RepairReport,
    /// Object prefixes still to list, with the blobs wanted under each.
    prefixes: BTreeMap<String, Vec<Wanted>>,
    /// Missing objects this Mac holds, to upload one at a time.
    uploads: VecDeque<Wanted>,
    upload: Option<(JobId, Wanted)>,
}

impl Repair {
    pub fn new() -> Self {
        Self {
            stage: Stage::Heads,
            report: RepairReport::default(),
            prefixes: BTreeMap::new(),
            uploads: VecDeque::new(),
            upload: None,
        }
    }

    /// Advances the repair by at most one direct remote call. The report
    /// once it is done.
    pub fn pump(
        &mut self,
        ctx: &mut Ctx<'_>,
        publisher: &mut Publisher,
    ) -> anyhow::Result<Option<RepairReport>> {
        let stage = std::mem::replace(&mut self.stage, Stage::Heads);
        self.stage = match stage {
            Stage::Heads => Stage::Streams(streams(ctx)?),
            Stage::Streams(mut streams) => match streams.pop_front() {
                Some((stream, bound)) => {
                    self.stage = Stage::Streams(streams);
                    self.check_stream(ctx, stream, bound)?;
                    return Ok(None);
                }
                None => Stage::OwnHead,
            },
            Stage::OwnHead => own_head(ctx)?,
            Stage::Fetching(job) => match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => Stage::Fetching(job),
                Poll::Done => fetched(ctx)?,
                Poll::Lost => Stage::OwnHead,
                Poll::Failed(error) => {
                    self.stage = Stage::OwnHead;
                    return Err(error);
                }
            },
            Stage::Rewrite => {
                if publisher.rewrite_head(ctx)? {
                    self.report.head_rewritten = true;
                    Stage::Rewriting
                } else {
                    Stage::Rewrite
                }
            }
            Stage::Rewriting if publisher.in_flight() > 0 => Stage::Rewriting,
            Stage::Rewriting | Stage::Listing => {
                self.prefixes = self.wanted(ctx)?;
                Stage::Objects
            }
            Stage::Objects => {
                self.stage = Stage::Objects;
                return self.objects(ctx);
            }
        };
        Ok(None)
    }

    /// One step of the object check: the running upload, the next upload,
    /// or the next prefix's listing.
    fn objects(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<Option<RepairReport>> {
        if let Some((job, wanted)) = self.upload.take() {
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => self.upload = Some((job, wanted)),
                Poll::Done => {
                    ctx.ledger.mark_remote(&[wanted.0])?;
                    staging::unstage(ctx.ledger, ctx.paths, wanted.0)?;
                    self.report.reuploaded.push(wanted.2);
                }
                Poll::Lost => self.uploads.push_front(wanted),
                Poll::Failed(error) => {
                    self.uploads.push_front(wanted);
                    return Err(error);
                }
            }
            return Ok(None);
        }
        if let Some(wanted) = self.uploads.pop_front() {
            self.start_upload(ctx, wanted)?;
            return Ok(None);
        }
        match self.prefixes.pop_first() {
            Some((prefix, wanted)) => {
                self.check_objects(ctx, &prefix, wanted)?;
                Ok(None)
            }
            None => Ok(Some(std::mem::take(&mut self.report))),
        }
    }

    fn check_stream(&mut self, ctx: &Ctx<'_>, stream: StreamId, bound: u64) -> anyhow::Result<()> {
        self.report.streams += 1;
        let ranges: Vec<(u64, u64)> = ctx
            .remote
            .list(&format!("logs/{stream}"))?
            .iter()
            .filter_map(|entry| segment_range(&entry.key))
            .collect();
        for (first, last) in gaps(ranges, bound) {
            self.report
                .gaps
                .push(format!("stream {stream}: sequences {first} to {last}"));
        }
        Ok(())
    }

    /// Every current file winner with a blob value, grouped by the object
    /// prefix it is listed under.
    fn wanted(&mut self, ctx: &Ctx<'_>) -> anyhow::Result<BTreeMap<String, Vec<Wanted>>> {
        let mut by_prefix: BTreeMap<String, Vec<Wanted>> = BTreeMap::new();
        for (target, candidates) in ctx.ledger.all_candidates()? {
            let Target::File(path) = target else {
                continue;
            };
            let Some(Value::Blob { sha256, len }) = winner(&candidates).map(|c| c.value.clone())
            else {
                continue;
            };
            self.report.objects += 1;
            let key = layout::object(&sha256);
            let prefix = key.rsplit_once('/').map_or(key.as_str(), |(dir, _)| dir);
            by_prefix.entry(prefix.to_owned()).or_default().push((
                sha256,
                len,
                path.as_str().to_owned(),
            ));
        }
        Ok(by_prefix)
    }

    /// Lists one prefix. A missing object is marked not remote, then queued
    /// for upload when this Mac has its bytes and reported otherwise.
    fn check_objects(
        &mut self,
        ctx: &mut Ctx<'_>,
        prefix: &str,
        wanted: Vec<Wanted>,
    ) -> anyhow::Result<()> {
        let present: BTreeSet<String> = ctx
            .remote
            .list(prefix)?
            .into_iter()
            .map(|entry| entry.key)
            .collect();
        let mut queued = BTreeSet::new();
        for item in wanted {
            if present.contains(&layout::object(&item.0)) {
                continue;
            }
            if let Some(blob) = ctx.ledger.blob(item.0)? {
                ctx.ledger.put_blob(
                    item.0,
                    &Blob {
                        remote: false,
                        ..blob
                    },
                )?;
            }
            if queued.contains(&item.0) {
                continue;
            }
            if available(ctx, item.0)? {
                queued.insert(item.0);
                self.uploads.push_back(item);
            } else {
                self.report.missing.push(item.2);
            }
        }
        Ok(())
    }

    /// Starts the upload of `wanted` when its slot is free, or queues it
    /// again.
    fn start_upload(&mut self, ctx: &mut Ctx<'_>, wanted: Wanted) -> anyhow::Result<()> {
        let slot = if ctx.transfers.is_large(wanted.1) {
            Slot::LargeUp
        } else {
            Slot::SmallUp
        };
        let source = ctx.paths.staged(&wanted.0);
        let key = layout::object(&wanted.0);
        let started = ctx.transfers.start(
            ctx.remote,
            slot,
            wanted.2.clone(),
            Some(wanted.1),
            |remote| remote.start_put(&source, &key, PutMode::Immutable),
        )?;
        match started {
            Some(job) => self.upload = Some((job, wanted)),
            None => self.uploads.push_front(wanted),
        }
        Ok(())
    }
}

/// Lists `heads/`: every stream, with the last sequence this Mac knows of
/// it.
fn streams(ctx: &Ctx<'_>) -> anyhow::Result<VecDeque<(StreamId, u64)>> {
    let own = ctx.ledger.stream();
    let mut out = VecDeque::new();
    for entry in ctx.remote.list("heads")? {
        let Some(stream) = entry
            .key
            .strip_prefix("heads/")
            .and_then(|name| name.strip_suffix(".json"))
            .and_then(|name| name.parse::<StreamId>().ok())
        else {
            continue;
        };
        let bound = if stream == own {
            last_durable(ctx)?
        } else {
            ctx.ledger.cursor(stream)?.map_or(0, |cursor| cursor.seq)
        };
        out.push_back((stream, bound));
    }
    Ok(out)
}

/// The last sequence of this stream's newest durable segment.
fn last_durable(ctx: &Ctx<'_>) -> anyhow::Result<u64> {
    Ok(ctx
        .ledger
        .own_segments(1)?
        .last()
        .map_or(0, |segment| segment.last))
}

/// Starts fetching this stream's head, or asks for a rewrite when it is
/// missing and this stream has durable segments.
fn own_head(ctx: &mut Ctx<'_>) -> anyhow::Result<Stage> {
    let key = layout::head(&ctx.ledger.stream());
    if ctx.remote.stat(&key)?.is_none() {
        return Ok(if last_durable(ctx)? > 0 {
            Stage::Rewrite
        } else {
            Stage::Listing
        });
    }
    let file = ctx.paths.incoming.join(HEAD_FILE);
    let job = ctx
        .transfers
        .start(ctx.remote, Slot::ControlDown, key.clone(), None, |remote| {
            remote.start_get(&key, &file)
        })?;
    Ok(job.map_or(Stage::OwnHead, Stage::Fetching))
}

/// The fetched head: rewritten when it names an older last sequence than
/// this stream's newest durable segment.
fn fetched(ctx: &Ctx<'_>) -> anyhow::Result<Stage> {
    let file = ctx.paths.incoming.join(HEAD_FILE);
    let bytes = fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
    remove_if_present(&file)?;
    let last = last_durable(ctx)?;
    let behind = match Head::parse(&bytes) {
        Ok(head) => head.last_seq < last,
        Err(_) => true,
    };
    Ok(if behind {
        Stage::Rewrite
    } else {
        Stage::Listing
    })
}

/// `(first, last)` of a segment key, `logs/<stream>/<first>-<last>.<hex>.jsonl`.
fn segment_range(key: &str) -> Option<(u64, u64)> {
    let name = key.rsplit('/').next()?;
    let (range, _) = name.split_once('.')?;
    let (first, last) = range.split_once('-')?;
    Some((first.parse().ok()?, last.parse().ok()?))
}

/// The sequences from 1 to `bound` that no range covers, as ranges.
fn gaps(mut ranges: Vec<(u64, u64)>, bound: u64) -> Vec<(u64, u64)> {
    ranges.sort_unstable();
    let mut out = Vec::new();
    let mut next = 1;
    for (first, last) in ranges {
        if next > bound {
            break;
        }
        if first > next {
            out.push((next, (first - 1).min(bound)));
        }
        next = next.max(last.saturating_add(1));
    }
    if next <= bound {
        out.push((next, bound));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_name_every_uncovered_sequence_up_to_the_bound() {
        assert_eq!(gaps(vec![(1, 3), (4, 9)], 9), vec![]);
        assert_eq!(gaps(vec![(4, 9), (1, 2)], 9), vec![(3, 3)]);
        assert_eq!(gaps(vec![(1, 2)], 5), vec![(3, 5)]);
        assert_eq!(gaps(vec![(3, 4), (8, 9)], 6), vec![(1, 2), (5, 6)]);
        assert_eq!(gaps(Vec::new(), 0), vec![]);
        assert_eq!(gaps(vec![(1, 2)], 0), vec![], "nothing known, nothing owed");
    }

    #[test]
    fn a_segment_key_names_its_range() {
        assert_eq!(
            segment_range("logs/s/0000000000000040-0000000000000042.5891b5b522d5df08.jsonl"),
            Some((40, 42))
        );
        assert_eq!(segment_range("logs/s/stray.txt"), None);
    }
}
