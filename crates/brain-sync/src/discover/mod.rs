//! The discover pump (design 4.5, plan units M1.6, M2.3 and M2.5): list
//! `heads/`, fetch the heads that changed, fetch the segments past each
//! cursor, and insert each segment with its cursor in one transaction, in
//! sequence order, reading it line by line. Every fetch is a job in the
//! control download slot, one at a time, stream after stream.
//!
//! A stream that fails (a line that does not decode, a gap, a failed job) is
//! stopped for this cycle and reported when the cycle ends; the others
//! proceed. M2.6 refines this.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};

use crate::engine::Ctx;
use crate::model::StreamId;
use crate::publish::head::Head;
use crate::publish::{remove_if_present, segment};
use crate::remote::JobId;
use crate::transfer::{Poll, Slot};

/// The discover pump. At most one cycle runs.
#[derive(Default)]
pub(crate) struct Discoverer {
    cycle: Option<Cycle>,
}

struct Cycle {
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

/// One remote stream whose head changed.
struct StreamWork {
    stream: StreamId,
    /// The head's `(mod_time_ms, size)` from the listing, stored once consumed.
    seen: (i64, u64),
    phase: Phase,
}

enum Phase {
    /// The head is still to be fetched.
    Head,
    /// The segments to fetch and insert, in sequence order.
    Segments(VecDeque<Fetch>),
    Done,
    Failed(String),
}

impl Phase {
    const fn open(&self) -> bool {
        matches!(self, Self::Head | Self::Segments(_))
    }
}

/// One segment to download and apply.
struct Fetch {
    first: u64,
    last: u64,
    key: String,
}

impl Discoverer {
    pub fn busy(&self) -> bool {
        self.cycle.is_some()
    }

    /// Lists the heads and queues each one that changed.
    pub fn start(&mut self, ctx: &Ctx<'_>) -> anyhow::Result<()> {
        let own = ctx.ledger.stream();
        let mut streams = Vec::new();
        for entry in ctx.remote.list("heads")? {
            let Some(stream) = stream_of(&entry.key) else {
                continue;
            };
            if stream == own {
                continue;
            }
            let cursor = ctx.ledger.cursor(stream)?;
            if cursor.is_some_and(|cursor| {
                cursor.head_mtime_ms == Some(entry.mod_time_ms)
                    && cursor.head_size == Some(entry.size)
            }) {
                continue;
            }
            streams.push(StreamWork {
                stream,
                seen: (entry.mod_time_ms, entry.size),
                phase: Phase::Head,
            });
        }
        self.cycle = Some(Cycle { streams, job: None });
        Ok(())
    }

    /// Harvests the running fetch and starts the next one. When the cycle
    /// ends, the consumed heads are recorded and any failed stream is an
    /// error.
    pub fn pump(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<Found> {
        let Some(cycle) = self.cycle.as_mut() else {
            return Ok(Found::default());
        };
        let mut found = Found::default();
        if let Some((job, index)) = cycle.job.take() {
            let work = &mut cycle.streams[index];
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => cycle.job = Some((job, index)),
                Poll::Done => {
                    if let Err(error) = work.fetched(ctx, &mut found.inserted) {
                        work.phase = Phase::Failed(format!("{error:#}"));
                    }
                }
                Poll::Failed(error) => work.phase = Phase::Failed(format!("{error:#}")),
                // Fetched again below.
                Poll::Lost => {}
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
        if cycle.job.is_some() || cycle.streams.iter().any(|work| work.phase.open()) {
            return Ok(found);
        }
        let mut failures = Vec::new();
        for work in self
            .cycle
            .take()
            .into_iter()
            .flat_map(|cycle| cycle.streams)
        {
            match work.phase {
                Phase::Failed(why) => failures.push(format!("stream {}: {why}", work.stream)),
                _ => ctx
                    .ledger
                    .set_head_seen(work.stream, work.seen.0, work.seen.1)?,
            }
        }
        if !failures.is_empty() {
            bail!(
                "discover stopped {} stream(s): {}",
                failures.len(),
                failures.join("; ")
            );
        }
        found.completed = true;
        Ok(found)
    }
}

impl StreamWork {
    /// Starts fetching what this stream needs next: its head, or its next
    /// segment.
    fn fetch(&self, ctx: &mut Ctx<'_>) -> anyhow::Result<Option<JobId>> {
        let (key, dest) = match &self.phase {
            Phase::Head => (
                crate::layout::head(&self.stream),
                head_file(ctx, self.stream),
            ),
            Phase::Segments(fetches) => {
                let Some(fetch) = fetches.front() else {
                    return Ok(None);
                };
                (fetch.key.clone(), segment_file(ctx, &fetch.key))
            }
            Phase::Done | Phase::Failed(_) => return Ok(None),
        };
        ctx.transfers
            .start(ctx.remote, Slot::ControlDown, key.clone(), None, |remote| {
                remote.start_get(&key, &dest)
            })
    }

    /// Consumes what the finished fetch downloaded.
    fn fetched(&mut self, ctx: &mut Ctx<'_>, inserted: &mut usize) -> anyhow::Result<()> {
        let next = match &mut self.phase {
            Phase::Head => self.read_head(ctx)?,
            Phase::Segments(fetches) => {
                if let Some(fetch) = fetches.pop_front() {
                    *inserted += apply(ctx, self.stream, &fetch)?;
                }
                if fetches.is_empty() {
                    Phase::Done
                } else {
                    return Ok(());
                }
            }
            Phase::Done | Phase::Failed(_) => return Ok(()),
        };
        self.phase = next;
        Ok(())
    }

    /// Reads the fetched head and picks the segments that cover the gap past
    /// the cursor.
    fn read_head(&self, ctx: &Ctx<'_>) -> anyhow::Result<Phase> {
        let file = head_file(ctx, self.stream);
        let bytes = fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
        remove_if_present(&file)?;
        let head = Head::parse(&bytes).context("reading the head")?;
        ensure!(
            head.stream == self.stream,
            "the head names stream {}",
            head.stream
        );
        let cursor = ctx
            .ledger
            .cursor(self.stream)?
            .map_or(0, |cursor| cursor.seq);
        ensure!(
            head.last_seq >= cursor,
            "the head went back from sequence {cursor} to {}",
            head.last_seq
        );
        if head.last_seq == cursor {
            return Ok(Phase::Done);
        }
        let listed: Vec<(u64, u64, String)> = head
            .segments
            .into_iter()
            .map(|segment| (segment.first, segment.last, segment.name))
            .collect();
        let chosen = if let Some(chosen) = cover(listed, cursor, head.last_seq) {
            chosen
        } else {
            // The head does not reach back far enough: pick by name.
            let logs = ctx.remote.list(&format!("logs/{}", self.stream))?;
            let named = logs
                .into_iter()
                .filter_map(|entry| segment::span(&entry.key).map(|(f, l)| (f, l, entry.key)))
                .collect();
            cover(named, cursor, head.last_seq).with_context(|| {
                format!(
                    "no segments cover sequences {} to {}",
                    cursor + 1,
                    head.last_seq
                )
            })?
        };
        Ok(Phase::Segments(
            chosen
                .into_iter()
                .map(|(first, last, key)| Fetch { first, last, key })
                .collect(),
        ))
    }
}

/// The segments that run without a gap from `cursor + 1` to `last_seq`, or
/// `None` when `segments` do not reach.
fn cover(
    mut segments: Vec<(u64, u64, String)>,
    cursor: u64,
    last_seq: u64,
) -> Option<Vec<(u64, u64, String)>> {
    segments.sort();
    let mut next = cursor + 1;
    let mut out = Vec::new();
    for (first, last, key) in segments {
        if last < next {
            continue;
        }
        if first != next {
            return None;
        }
        next = last + 1;
        out.push((first, last, key));
        if next > last_seq {
            return Some(out);
        }
    }
    None
}

/// Reads a downloaded segment line by line and inserts it with its cursor in
/// one transaction. Returns how many revisions were new.
fn apply(ctx: &mut Ctx<'_>, stream: StreamId, fetch: &Fetch) -> anyhow::Result<usize> {
    let file = segment_file(ctx, &fetch.key);
    let cursor = ctx.ledger.cursor(stream)?.map_or(0, |cursor| cursor.seq);
    ensure!(
        fetch.first == cursor + 1,
        "segment {} does not follow the cursor at {cursor}",
        fetch.key
    );
    let inserted = insert_file(ctx, stream, fetch, &file);
    remove_if_present(&file)?;
    inserted.with_context(|| format!("segment {}", fetch.key))
}

fn insert_file(
    ctx: &mut Ctx<'_>,
    stream: StreamId,
    fetch: &Fetch,
    file: &Path,
) -> anyhow::Result<usize> {
    let input = File::open(file).with_context(|| format!("reading {}", file.display()))?;
    let mut reader = segment::Reader::new(BufReader::new(input), stream, fetch.first, fetch.last);
    let mut insert = ctx.ledger.insert_segment(stream)?;
    while let Some((revision, seq)) = reader.next_revision()? {
        insert.insert(&revision, seq)?;
    }
    reader.finish()?;
    insert.commit(fetch.last)
}

fn stream_of(key: &str) -> Option<StreamId> {
    key.strip_prefix("heads/")?
        .strip_suffix(".json")?
        .parse()
        .ok()
}

fn head_file(ctx: &Ctx<'_>, stream: StreamId) -> PathBuf {
    ctx.paths.incoming.join(format!("head-{stream}.json"))
}

fn segment_file(ctx: &Ctx<'_>, key: &str) -> PathBuf {
    ctx.paths.incoming.join(segment::file_name(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(first: u64, last: u64) -> (u64, u64, String) {
        (first, last, format!("{first}-{last}"))
    }

    #[test]
    fn cover_picks_the_segments_past_the_cursor() {
        let all = vec![seg(4, 6), seg(1, 3), seg(7, 7)];
        let picked = cover(all.clone(), 3, 7).unwrap();
        assert_eq!(picked, vec![seg(4, 6), seg(7, 7)]);
        assert_eq!(cover(all, 0, 7).unwrap().len(), 3);
    }

    #[test]
    fn cover_refuses_a_gap_or_a_short_list() {
        assert_eq!(cover(vec![seg(5, 6)], 3, 6), None);
        assert_eq!(cover(vec![seg(4, 5)], 3, 7), None);
    }
}
