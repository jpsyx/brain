//! Checked, generation-local FIFO request queue for Main.
//!
//! Payloads are removed from the sendable queue **before** crossing spawn or
//! transport boundaries so close, failure, teardown, or uncertain delivery can
//! never replay them. Prompt content is never logged or persisted.

use std::collections::VecDeque;

pub(crate) const DELIVERY_UNCERTAIN: &str =
    "Delivery uncertain. Check the conversation before sending again.";

/// Content-free delivery disposition of one Main request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Submission {
    Queued,
    HandedOff,
    #[allow(dead_code)] // Used in unit tests and failure classification.
    DefinitelyUnsent,
    Uncertain,
}

/// Pure decision: `LaunchRequest::initial_prompt` is used **only** for a
/// non-blank payload that initiated a closed launch.
#[must_use]
pub(crate) fn use_initial_prompt(opening: bool, payload: Option<&str>) -> bool {
    opening && payload.is_some_and(|text| !text.trim().is_empty())
}

/// One queued Main prompt bound to a single launch generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MainRequest {
    pub(crate) sequence_id: u64,
    pub(crate) generation: u64,
    payload: String,
}

impl MainRequest {
    #[must_use]
    pub(crate) fn into_payload(self) -> String {
        self.payload
    }
}

/// Checked sequence counter and generation-local FIFO for Main requests.
#[derive(Debug)]
pub(crate) struct MainRequestQueue {
    next_sequence: u64,
    queued: VecDeque<MainRequest>,
    last_disposition: Option<(u64, Submission)>,
}

impl Default for MainRequestQueue {
    fn default() -> Self {
        Self {
            next_sequence: 1,
            queued: VecDeque::new(),
            last_disposition: None,
        }
    }
}

impl MainRequestQueue {
    /// Enqueue a non-blank payload pinned to `generation` with a checked
    /// monotonic sequence ID (distinct even for identical text).
    pub(crate) fn enqueue(&mut self, generation: u64, payload: &str) -> Result<u64, &'static str> {
        let trimmed = payload.trim();
        if trimmed.is_empty() {
            return Err("blank request ignored");
        }
        let seq = self.next_sequence;
        self.next_sequence = seq
            .checked_add(1)
            .ok_or("main request sequence counter exhausted")?;
        self.queued.push_back(MainRequest {
            sequence_id: seq,
            generation,
            payload: trimmed.to_owned(),
        });
        self.last_disposition = Some((seq, Submission::Queued));
        Ok(seq)
    }

    /// Remove and return the next queued request for `generation` **before**
    /// crossing any transport boundary. Drops any stale requests from earlier
    /// generations.
    pub(crate) fn pop_next_for_generation(&mut self, generation: u64) -> Option<MainRequest> {
        while let Some(front) = self.queued.front() {
            if front.generation != generation {
                let _ = self.queued.pop_front();
                continue;
            }
            return self.queued.pop_front();
        }
        None
    }

    /// Record a content-free disposition for `sequence_id`.
    pub(crate) const fn record_disposition(&mut self, sequence_id: u64, disposition: Submission) {
        self.last_disposition = Some((sequence_id, disposition));
    }

    /// Discard all unsent queued requests (on Close, failure, teardown, or
    /// uncertainty) and return the discarded count.
    pub(crate) fn discard_all(&mut self) -> usize {
        let count = self.queued.len();
        self.queued.clear();
        count
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) const fn last_disposition(&self) -> Option<(u64, Submission)> {
        self.last_disposition
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn use_initial_prompt_only_for_non_blank_opening_payload() {
        assert!(!use_initial_prompt(false, Some("follow-up")));
        assert!(!use_initial_prompt(true, Some("  ")));
        assert!(!use_initial_prompt(true, None));
        assert!(use_initial_prompt(true, Some("start task")));
    }

    #[test]
    fn queue_assigns_distinct_sequences_and_pops_before_transport() {
        let mut q = MainRequestQueue::default();
        let s1 = q.enqueue(10, "same text").unwrap();
        let s2 = q.enqueue(10, "same text").unwrap();
        assert_ne!(s1, s2);
        assert!(q.enqueue(10, "   ").is_err());

        let first = q.pop_next_for_generation(10).unwrap();
        assert_eq!(first.sequence_id, s1);
        assert_eq!(first.into_payload(), "same text");

        q.record_disposition(s1, Submission::HandedOff);
        assert_eq!(q.last_disposition(), Some((s1, Submission::HandedOff)));
        assert_eq!(q.discard_all(), 1);
        assert!(q.pop_next_for_generation(10).is_none());
    }
}
