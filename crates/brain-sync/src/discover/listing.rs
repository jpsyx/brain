//! A stream's log listed in the background (M7.5, final review I4).
//!
//! When a head does not list the segments back to the cursor (a new reader,
//! or one more than 64 publishes behind), the stream's log is listed by a job
//! in the listing slot, never by a direct call: on a long history a listing
//! takes long and its reply is large. No step waits for it. The other streams
//! go on in the control slot meanwhile, and the cycle stays open, so the pass
//! does not settle, and first contact is not made, until it is done. Its
//! names are read back one at a time and only those that can cover the gap
//! are kept (`cover::Gap`). A listing that fails, or whose names cannot be
//! read, waits the retry delay of a failed transfer and runs again; a lost
//! one runs again at once. Neither is the step's error.

use std::sync::atomic::Ordering;

use super::cover::Gap;
use super::{Cycle, Phase, StreamWork};
use crate::engine::Ctx;
use crate::model::StreamId;
use crate::publish::segment::unreadable;
use crate::remote::{JobId, RemoteError};
use crate::transfer::{Poll, Slot};

/// The listing's label in progress reports, and its key for retries.
fn label(stream: StreamId) -> String {
    format!("the listing of logs/{stream}/")
}

impl Cycle {
    /// Polls the running listing and keeps what it found, or starts the
    /// next one when the slot is free and no retry waits.
    pub(super) fn list(&mut self, ctx: &mut Ctx<'_>) {
        let now = ctx.clock.now_ms();
        if let Some((job, index)) = self.listing.take() {
            let work = &mut self.streams[index];
            let label = label(work.stream);
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => self.listing = Some((job, index)),
                Poll::Done => match work.listed(ctx, job) {
                    Ok(phase) => {
                        ctx.transfers.succeeded([label.as_str()]);
                        work.phase = phase;
                    }
                    Err(_) => ctx.transfers.failed([label.as_str()], now),
                },
                Poll::Failed(_) => ctx.transfers.failed([label.as_str()], now),
                // Listed again below.
                Poll::Lost => {}
            }
        }
        if self.listing.is_some() || !ctx.transfers.free(Slot::Listing) {
            return;
        }
        let Some(index) = self.streams.iter().position(|work| {
            matches!(work.phase, Phase::Listing { .. })
                && ctx.transfers.may_start(&label(work.stream), now)
        }) else {
            return;
        };
        let stream = self.streams[index].stream;
        let prefix = format!("logs/{stream}");
        let started =
            ctx.transfers
                .start(ctx.remote, Slot::Listing, label(stream), None, |remote| {
                    remote.start_list_names(&prefix)
                });
        match started {
            Ok(Some(job)) => self.listing = Some((job, index)),
            Ok(None) => {}
            Err(_) => ctx.transfers.failed([label(stream).as_str()], now),
        }
    }
}

impl StreamWork {
    /// Reads the finished listing's names, keeping those that can cover the
    /// gap, and picks the segments to fetch. Segments that do not cover it
    /// stop the stream for the cycle, as a head that cannot be read does.
    fn listed(&self, ctx: &Ctx<'_>, job: JobId) -> Result<Phase, RemoteError> {
        let Phase::Listing { cursor, last_seq } = self.phase else {
            return Err(RemoteError::Other(
                "the stream is not being listed".to_owned(),
            ));
        };
        let mut gap = Gap::new(cursor, last_seq);
        ctx.remote.listed_names(job, &mut |name| gap.offer(name))?;
        if let Some(kept) = &ctx.hooks.listing_kept {
            kept.fetch_max(gap.kept(), Ordering::Relaxed);
        }
        Ok(gap.cover().map_or_else(
            || {
                let why = unreadable(format!(
                    "no segments cover sequences {} to {last_seq}",
                    cursor + 1
                ));
                Phase::stopped(&why)
            },
            Phase::segments,
        ))
    }
}
