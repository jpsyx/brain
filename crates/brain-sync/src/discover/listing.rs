//! A stream's log listed in the background (M7.5, final review I4, and its
//! review F1).
//!
//! When a head does not list the segments back to the cursor (a new reader,
//! or one more than 64 publishes behind), the stream's log is listed by a job
//! in the listing slot, never by a direct call: on a long history a listing
//! takes long and its reply is large. No step waits for it, and the other
//! streams go on in the control slot meanwhile. Its names are read back one
//! at a time and only those that can cover the gap are kept (`cover::Gap`).
//!
//! A listing that fails, or whose names cannot be read, waits the retry
//! delay of a failed transfer; a lost one runs again at once. What happens
//! meanwhile depends on first contact:
//!
//! - Before it, the cycle waits for the stream (C16): the failure is the
//!   step's error, once, and the listing runs again once its delay passed.
//!   So does a listing whose slot another listing (a genesis) holds.
//! - After it, a stream whose listing fails, still waits out its delay, or
//!   finds the slot held by another listing is stopped for the cycle with
//!   the reason, a discover error. Its head is not consumed, so the next
//!   cycle reads it again, and the cycle ends, so downloads, polls and other
//!   streams never wait on a listing that does not run.

use std::sync::atomic::Ordering;

use super::Cycle;
use super::cover::Gap;
use super::stream::{Phase, StreamWork};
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
    /// Polls the running listing and keeps what it found, then starts the
    /// next one. Returns a listing failure to report as the step's error,
    /// which happens only before first contact.
    pub(super) fn list(&mut self, ctx: &mut Ctx<'_>, contacted: bool) -> Option<String> {
        let now = ctx.clock.now_ms();
        let mut report = None;
        if let Some((job, index)) = self.listing.take() {
            let work = &mut self.streams[index];
            let failed = match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => {
                    self.listing = Some((job, index));
                    None
                }
                Poll::Done => match work.listed(ctx, job) {
                    Ok(phase) => {
                        ctx.transfers.succeeded([label(work.stream).as_str()]);
                        work.phase = phase;
                        None
                    }
                    Err(error) => Some(format!("reading {}: {error}", label(work.stream))),
                },
                Poll::Failed(error) => Some(format!("{error:#}")),
                // Listed again below.
                Poll::Lost => None,
            };
            if let Some(why) = failed {
                report = work.listing_failed(ctx, now, contacted, why);
            }
        }
        if self.listing.is_some() {
            return report;
        }
        for (index, work) in self.streams.iter_mut().enumerate() {
            if !matches!(work.phase, Phase::Listing { .. }) {
                continue;
            }
            let label = label(work.stream);
            let blocked = if !ctx.transfers.may_start(&label, now) {
                Some(format!("{label} waits to be tried again after it failed"))
            } else if !ctx.transfers.free(Slot::Listing) {
                Some(format!(
                    "{label} waits for the listing slot, which another listing holds"
                ))
            } else {
                None
            };
            if let Some(why) = blocked {
                if contacted {
                    work.phase = Phase::Failed(why);
                }
                continue;
            }
            let prefix = format!("logs/{}", work.stream);
            let started = ctx
                .transfers
                .start(ctx.remote, Slot::Listing, label, None, |remote| {
                    remote.start_list_names(&prefix)
                });
            match started {
                Ok(Some(job)) => {
                    self.listing = Some((job, index));
                    break;
                }
                // The slot was free a moment ago.
                Ok(None) => {}
                Err(error) => {
                    let failed = work.listing_failed(ctx, now, contacted, format!("{error:#}"));
                    report = report.or(failed);
                }
            }
        }
        report
    }
}

impl StreamWork {
    /// The listing of this stream failed: it waits the retry delay. After
    /// first contact the stream stops for the cycle; before it, the reason
    /// is returned to report.
    fn listing_failed(
        &mut self,
        ctx: &mut Ctx<'_>,
        now: i64,
        contacted: bool,
        why: String,
    ) -> Option<String> {
        ctx.transfers.failed([label(self.stream).as_str()], now);
        if contacted {
            self.phase = Phase::Failed(why);
            None
        } else {
            Some(why)
        }
    }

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
