//! Catch-ups that failed after first contact (M7.6 B9, review I1).
//!
//! The runner reads `discover_error` as "a cycle ended without consuming
//! every stream" and `checked` as "a cycle consumed them all": it backs its
//! polls off on the first and resets them on the second. So a catch-up's
//! failure is reported once, with the end of a cycle, never in the middle of
//! one, and its stream then waits before it is handed over again: 5 s after
//! its first failure, doubling to 300 s, on the engine's clock (the poll's
//! own backoff). Every cycle that reads its head meanwhile fails the stream,
//! so no `checked` resets the poll's backoff while it waits, and a listing
//! that keeps failing runs about as rarely as it did inside the cycle
//! (M7.5). A slice whose segments fail waits the same way (slice review
//! A1): its cycle already reports it as a stream it stopped, so it is
//! recorded as reported, and its log is not listed again until the wait
//! passes. A catch-up, or a slice, that finds its stream unreadable waits
//! the same way (M7.6 whole-spec review I-A): its `unreadable_revision` row
//! reports it, so it is no failure, and a cycle that reads its head
//! meanwhile marks the stream unreadable again instead of failing it, so a
//! stream whose log has a hole is listed at most every 300 s, not on every
//! cycle. A slice inserted in full, a consumed head, or a stream gone from
//! `heads/` forgets its failures; a listing that ends does not, so a
//! catch-up whose slices keep failing waits longer each time too.

use std::collections::{BTreeMap, BTreeSet};

use crate::model::StreamId;

const FIRST_WAIT_MS: i64 = 5_000;
const LAST_WAIT_MS: i64 = 300_000;

struct Failure {
    /// Failures in a row.
    count: u32,
    /// The stream is not handed over again before this time.
    until_ms: i64,
    why: String,
    reported: bool,
    /// The last one found the stream unreadable rather than failing.
    unreadable: bool,
}

/// Why a stream waits before it is handed over again.
pub(super) enum Wait<'a> {
    /// Its catch-up, or a slice of it, failed.
    Failed,
    /// Its catch-up found it unreadable, for this reason.
    Unreadable(&'a str),
}

/// The failed catch-ups, by stream.
#[derive(Default)]
pub(super) struct Failures(BTreeMap<StreamId, Failure>);

impl Failures {
    /// `stream`'s catch-up failed at `now_ms` because of `why`.
    pub fn record(&mut self, stream: StreamId, why: String, now_ms: i64) {
        self.insert(stream, why, now_ms, false, false);
    }

    /// A slice of `stream`'s catch-up failed at `now_ms`. Its cycle reports
    /// it as a stream it stopped, so it is recorded as reported.
    pub fn slice_failed(&mut self, stream: StreamId, why: String, now_ms: i64) {
        self.insert(stream, why, now_ms, true, false);
    }

    /// `stream`'s catch-up, or a slice of it, found the stream unreadable at
    /// `now_ms` because of `why`. Its `unreadable_revision` row reports it,
    /// so it is recorded as reported.
    pub fn unreadable(&mut self, stream: StreamId, why: String, now_ms: i64) {
        self.insert(stream, why, now_ms, true, true);
    }

    fn insert(
        &mut self,
        stream: StreamId,
        why: String,
        now_ms: i64,
        reported: bool,
        unreadable: bool,
    ) {
        let count = self
            .0
            .get(&stream)
            .map_or(1, |failure| failure.count.saturating_add(1));
        let failure = Failure {
            count,
            until_ms: now_ms.saturating_add(wait_ms(count)),
            why,
            reported,
            unreadable,
        };
        self.0.insert(stream, failure);
    }

    /// Why `stream` still waits after its last failure, if it does.
    pub fn waits(&self, stream: StreamId, now_ms: i64) -> Option<Wait<'_>> {
        let failure = self
            .0
            .get(&stream)
            .filter(|failure| now_ms < failure.until_ms)?;
        Some(if failure.unreadable {
            Wait::Unreadable(&failure.why)
        } else {
            Wait::Failed
        })
    }

    pub fn forget(&mut self, stream: StreamId) {
        self.0.remove(&stream);
    }

    /// Forgets the reported failures of the streams not under `heads/`.
    pub fn keep_listed(&mut self, listed: &BTreeSet<StreamId>) {
        self.0
            .retain(|stream, failure| !failure.reported || listed.contains(stream));
    }

    /// A failure waits to be reported.
    pub fn unreported(&self) -> bool {
        self.0.values().any(|failure| !failure.reported)
    }

    /// The failures not reported yet, as one text, now reported. `None` when
    /// there are none.
    pub fn report(&mut self) -> Option<String> {
        let reasons: Vec<String> = self
            .0
            .iter_mut()
            .filter(|(_, failure)| !failure.reported)
            .map(|(stream, failure)| {
                failure.reported = true;
                format!("stream {stream}: {}", failure.why)
            })
            .collect();
        (!reasons.is_empty()).then(|| {
            format!(
                "catching up {} stream(s) failed: {}",
                reasons.len(),
                reasons.join("; ")
            )
        })
    }
}

/// The wait after `count` failures in a row.
fn wait_ms(count: u32) -> i64 {
    let doublings = count.saturating_sub(1).min(16);
    FIRST_WAIT_MS
        .saturating_mul(1 << doublings)
        .min(LAST_WAIT_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_waits_5_s_after_a_failure_doubling_to_300_s() {
        let waits: Vec<i64> = (1..=9).map(wait_ms).collect();
        assert_eq!(
            waits,
            [
                5_000, 10_000, 20_000, 40_000, 80_000, 160_000, 300_000, 300_000, 300_000
            ]
        );
        assert_eq!(wait_ms(u32::MAX), 300_000);
    }
}
