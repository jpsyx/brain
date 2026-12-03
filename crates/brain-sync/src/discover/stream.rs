//! One stream's work inside a discover cycle: its head, then the segments
//! past its cursor.

use std::collections::VecDeque;
use std::fs;

use anyhow::Context;

use super::apply::{apply, head_file, segment_file};
use super::cover::cover;
use crate::engine::Ctx;
use crate::model::StreamId;
use crate::publish::head::Head;
use crate::publish::remove_if_present;
use crate::publish::segment::{Unreadable, unreadable};
use crate::remote::JobId;
use crate::transfer::Slot;

/// One remote stream whose head changed.
pub(super) struct StreamWork {
    pub(super) stream: StreamId,
    /// The head's `(mod_time_ms, size)` from the listing, stored once consumed.
    pub(super) seen: (i64, u64),
    pub(super) phase: Phase,
    /// Whether it joined with a catch-up's segments, and how far they got.
    pub(super) slice: Slice,
}

/// A stream's catch-up slice in this cycle (M7.6 B9, slice review A1 and M3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slice {
    /// It joined with its head: no slice.
    None,
    /// Its slice is being inserted, or stopped before it was all inserted.
    Running,
    /// Its slice was inserted in full.
    Applied,
}

pub(super) enum Phase {
    /// The head is still to be fetched.
    Head,
    /// The stream is with a catch-up beside the cycle (`catch_up`): its head
    /// does not list the segments back to the cursor, or the catch-up keeps
    /// the segments past this cycle's slice. Its head is not consumed.
    Deferred,
    /// The segments to fetch and insert, in sequence order, and what
    /// follows them.
    Segments(VecDeque<Fetch>, Then),
    Done,
    /// A transfer failed: the step's error once the cycle ends.
    Failed(String),
    /// The stream's content cannot be read: a pending row.
    Unreadable(String),
}

/// What follows a stream's segments once they are all inserted.
#[derive(Clone, Copy)]
pub(super) enum Then {
    /// They came from the head, which is consumed.
    Done,
    /// They are a slice of a catch-up that keeps the rest: the stream is
    /// handed back to it, and the next slice joins a later cycle.
    Deferred,
    /// They came from a catch-up now used up: the head is fetched again with
    /// the new cursor, and either feeds the rest or hands the stream over
    /// again.
    Head,
}

impl Phase {
    /// Waits for a fetch in the control download slot, and so keeps the
    /// cycle open.
    pub(super) const fn open(&self) -> bool {
        matches!(self, Self::Head | Self::Segments(..))
    }

    /// The phase a stream stops in after `error`.
    pub(super) fn stopped(error: &anyhow::Error) -> Self {
        let why = format!("{error:#}");
        if error.chain().any(<dyn std::error::Error>::is::<Unreadable>) {
            Self::Unreadable(why)
        } else {
            Self::Failed(why)
        }
    }
}

/// The segments `cover` chose, as fetches.
pub(super) fn fetches(chosen: Vec<(u64, u64, String)>) -> VecDeque<Fetch> {
    chosen
        .into_iter()
        .map(|(first, last, key)| Fetch { first, last, key })
        .collect()
}

/// One segment to download and apply.
pub(super) struct Fetch {
    pub(super) first: u64,
    pub(super) last: u64,
    pub(super) key: String,
}

/// A stream handed to a catch-up: the cursor, and the head's `last_seq`.
pub(super) type HandOver = (u64, u64);

impl StreamWork {
    /// Starts fetching what this stream needs next: its head, or its next
    /// segment.
    pub(super) fn fetch(&self, ctx: &mut Ctx<'_>) -> anyhow::Result<Option<JobId>> {
        let (key, dest) = match &self.phase {
            Phase::Head => (
                crate::layout::head(&self.stream),
                head_file(ctx, self.stream),
            ),
            Phase::Segments(fetches, _) => {
                let Some(fetch) = fetches.front() else {
                    return Ok(None);
                };
                (fetch.key.clone(), segment_file(ctx, &fetch.key))
            }
            Phase::Deferred | Phase::Done | Phase::Failed(_) | Phase::Unreadable(_) => {
                return Ok(None);
            }
        };
        ctx.transfers
            .start(ctx.remote, Slot::ControlDown, key.clone(), None, |remote| {
                remote.start_get(&key, &dest)
            })
    }

    /// Consumes what the finished fetch downloaded. Returns a hand-over
    /// when the head does not list the segments back to the cursor; the
    /// caller sets the phase then.
    pub(super) fn fetched(
        &mut self,
        ctx: &mut Ctx<'_>,
        inserted: &mut usize,
    ) -> anyhow::Result<Option<HandOver>> {
        match &mut self.phase {
            Phase::Head => return self.read_head(ctx),
            Phase::Segments(fetches, then) => {
                if let Some(fetch) = fetches.pop_front() {
                    *inserted += apply(ctx, self.stream, &fetch)?;
                }
                if fetches.is_empty() {
                    self.phase = match *then {
                        Then::Done => Phase::Done,
                        Then::Deferred => Phase::Deferred,
                        Then::Head => Phase::Head,
                    };
                    if self.slice == Slice::Running {
                        self.slice = Slice::Applied;
                    }
                }
            }
            Phase::Deferred | Phase::Done | Phase::Failed(_) | Phase::Unreadable(_) => {}
        }
        Ok(None)
    }

    /// Reads the fetched head and picks the segments that cover the gap past
    /// the cursor, or, when its list does not reach back that far, returns
    /// the hand-over.
    fn read_head(&mut self, ctx: &Ctx<'_>) -> anyhow::Result<Option<HandOver>> {
        let file = head_file(ctx, self.stream);
        let bytes = fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
        remove_if_present(&file)?;
        let head = Head::parse(&bytes)
            .map_err(|error| unreadable(format!("reading the head: {error}")))?;
        if head.stream != self.stream {
            return Err(unreadable(format!("the head names stream {}", head.stream)));
        }
        let cursor = ctx
            .ledger
            .cursor(self.stream)?
            .map_or(0, |cursor| cursor.seq);
        if head.last_seq < cursor {
            return Err(unreadable(format!(
                "the head went back from sequence {cursor} to {}",
                head.last_seq
            )));
        }
        if head.last_seq == cursor {
            self.phase = Phase::Done;
            return Ok(None);
        }
        let listed: Vec<(u64, u64, String)> = head
            .segments
            .into_iter()
            .map(|segment| (segment.first, segment.last, segment.name))
            .collect();
        let Some(chosen) = cover(listed, cursor, head.last_seq) else {
            return Ok(Some((cursor, head.last_seq)));
        };
        self.phase = Phase::Segments(fetches(chosen), Then::Done);
        Ok(None)
    }
}
