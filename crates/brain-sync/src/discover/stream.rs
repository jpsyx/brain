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
}

pub(super) enum Phase {
    /// The head is still to be fetched.
    Head,
    /// The head does not list the segments back to the cursor: the stream's
    /// log is to be listed, and the segments from `cursor + 1` to `last_seq`
    /// picked from it by name.
    Listing {
        cursor: u64,
        last_seq: u64,
    },
    /// The segments to fetch and insert, in sequence order.
    Segments(VecDeque<Fetch>),
    Done,
    /// A transfer failed: the step's error once the cycle ends.
    Failed(String),
    /// The stream's content cannot be read: a pending row.
    Unreadable(String),
}

impl Phase {
    pub(super) const fn open(&self) -> bool {
        matches!(self, Self::Head | Self::Listing { .. } | Self::Segments(_))
    }

    /// Waits for a fetch in the control download slot.
    pub(super) const fn fetching(&self) -> bool {
        matches!(self, Self::Head | Self::Segments(_))
    }

    pub(super) fn segments(chosen: Vec<(u64, u64, String)>) -> Self {
        Self::Segments(
            chosen
                .into_iter()
                .map(|(first, last, key)| Fetch { first, last, key })
                .collect(),
        )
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

/// One segment to download and apply.
pub(super) struct Fetch {
    pub(super) first: u64,
    pub(super) last: u64,
    pub(super) key: String,
}

impl StreamWork {
    /// Starts fetching what this stream needs next: its head, or its next
    /// segment.
    pub(super) fn fetch(&self, ctx: &mut Ctx<'_>) -> anyhow::Result<Option<JobId>> {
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
            Phase::Listing { .. } | Phase::Done | Phase::Failed(_) | Phase::Unreadable(_) => {
                return Ok(None);
            }
        };
        ctx.transfers
            .start(ctx.remote, Slot::ControlDown, key.clone(), None, |remote| {
                remote.start_get(&key, &dest)
            })
    }

    /// Consumes what the finished fetch downloaded.
    pub(super) fn fetched(
        &mut self,
        ctx: &mut Ctx<'_>,
        inserted: &mut usize,
    ) -> anyhow::Result<()> {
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
            Phase::Listing { .. } | Phase::Done | Phase::Failed(_) | Phase::Unreadable(_) => {
                return Ok(());
            }
        };
        self.phase = next;
        Ok(())
    }

    /// Reads the fetched head and picks the segments that cover the gap past
    /// the cursor, or, when its list does not reach back that far, has the
    /// stream's log listed.
    fn read_head(&self, ctx: &Ctx<'_>) -> anyhow::Result<Phase> {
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
            return Ok(Phase::Done);
        }
        let listed: Vec<(u64, u64, String)> = head
            .segments
            .into_iter()
            .map(|segment| (segment.first, segment.last, segment.name))
            .collect();
        Ok(cover(listed, cursor, head.last_seq).map_or(
            Phase::Listing {
                cursor,
                last_seq: head.last_seq,
            },
            Phase::segments,
        ))
    }
}
