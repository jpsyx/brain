use super::{ReceiverRuntime, ReceiverSyncGate};

pub(crate) enum SyncGatePoll {
    Waiting,
    Completed,
    Retry(u8),
    Exhausted,
}

#[derive(Clone, Copy)]
pub(crate) struct SyncGateObservation {
    now: std::time::Instant,
    latest_journal_id: Option<i64>,
    sync_running: bool,
}

impl SyncGateObservation {
    #[must_use]
    pub(crate) const fn new(
        now: std::time::Instant,
        latest_journal_id: Option<i64>,
        sync_running: bool,
    ) -> Self {
        Self {
            now,
            latest_journal_id,
            sync_running,
        }
    }
}

impl ReceiverRuntime {
    pub(crate) fn arm_sync_gate(
        &mut self,
        now: std::time::Instant,
        seen_journal_id: Option<i64>,
        attempts: u8,
    ) {
        self.sync_gate = Some(ReceiverSyncGate {
            seen_journal_id,
            launched_at: now,
            next_poll: now,
            attempts,
        });
    }

    /// Forgets an armed legacy gate; true when one was armed. The claimed
    /// job's next freshness tick takes whatever route the TUI has now.
    pub(crate) const fn disarm_sync_gate(&mut self) -> bool {
        self.sync_gate.take().is_some()
    }

    #[must_use]
    pub(crate) fn poll_sync_gate(
        &mut self,
        observation: SyncGateObservation,
    ) -> Option<SyncGatePoll> {
        let mut gate = self.sync_gate.take()?;
        if observation.now < gate.next_poll {
            self.sync_gate = Some(gate);
            return Some(SyncGatePoll::Waiting);
        }
        if journal_advanced(gate.seen_journal_id, observation.latest_journal_id) {
            return Some(SyncGatePoll::Completed);
        }
        if observation.sync_running
            || observation.now.duration_since(gate.launched_at)
                < crate::sync::freshness::SYNC_START_GRACE
        {
            gate.next_poll = observation.now + crate::sync::freshness::STATUS_POLL_INTERVAL;
            self.sync_gate = Some(gate);
            return Some(SyncGatePoll::Waiting);
        }
        if gate.attempts >= crate::sync::freshness::MAX_PULL_LAUNCH_ATTEMPTS {
            return Some(SyncGatePoll::Exhausted);
        }
        Some(SyncGatePoll::Retry(gate.attempts.saturating_add(1)))
    }
}

/// How long receiver work on a v2 workspace waits for the remote check it
/// asked for before it starts on local state (design 4.10, 7).
pub(crate) const ENGINE_FRESHNESS_LIMIT: std::time::Duration = std::time::Duration::from_secs(3);

/// The remote check a claimed run asked a v2 runner for: when, and the
/// `last_check_ms` the status showed just before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EngineFreshnessRequest {
    pub(crate) job: crate::state::ReceiverJobId,
    pub(crate) requested_at: std::time::Instant,
    pub(crate) seen_check_ms: Option<i64>,
}

/// Where a claimed run's v2 freshness wait stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EngineFreshness {
    Waiting,
    /// A check finished after the request and nothing is being applied.
    Checked,
    /// [`ENGINE_FRESHNESS_LIMIT`] passed: start on local state.
    LimitReached,
}

/// The v2 freshness decision: done once `status` shows a check newer than
/// `seen_check_ms` and is not applying, or once the limit passed since
/// `requested_at`. An unreadable status waits for the limit.
#[must_use]
pub(crate) fn engine_freshness(
    requested_at: std::time::Instant,
    now: std::time::Instant,
    seen_check_ms: Option<i64>,
    status: Option<&brain_sync::client::Status>,
) -> EngineFreshness {
    let checked = status.is_some_and(|status| {
        status.last_check_ms > seen_check_ms && status.phase != brain_sync::client::Phase::Applying
    });
    if checked {
        EngineFreshness::Checked
    } else if now.duration_since(requested_at) >= ENGINE_FRESHNESS_LIMIT {
        EngineFreshness::LimitReached
    } else {
        EngineFreshness::Waiting
    }
}

impl ReceiverRuntime {
    /// The remote check `job` already asked for, if any.
    #[must_use]
    pub(crate) fn engine_freshness_request(
        &self,
        job: crate::state::ReceiverJobId,
    ) -> Option<EngineFreshnessRequest> {
        self.engine_freshness.filter(|request| request.job == job)
    }

    pub(crate) const fn note_engine_freshness_request(&mut self, request: EngineFreshnessRequest) {
        self.engine_freshness = Some(request);
    }

    pub(crate) const fn clear_engine_freshness_request(&mut self) {
        self.engine_freshness = None;
    }
}

fn journal_advanced(seen: Option<i64>, latest: Option<i64>) -> bool {
    match (seen, latest) {
        (Some(seen), Some(latest)) => latest > seen,
        (None, Some(_)) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use brain_sync::client::{Phase, Status};

    use super::{ENGINE_FRESHNESS_LIMIT, EngineFreshness, engine_freshness};

    fn checked(last_check_ms: Option<i64>, phase: Phase) -> Status {
        let mut status = Status::unprepared(None);
        status.prepared = true;
        status.phase = phase;
        status.last_check_ms = last_check_ms;
        status
    }

    #[test]
    fn receiver_freshness_table() {
        let requested = Instant::now();
        let soon = requested + Duration::from_millis(400);
        let limit = requested + ENGINE_FRESHNESS_LIMIT;
        let before = checked(Some(100), Phase::Discovering);
        let after = checked(Some(200), Phase::Idle);
        let first = checked(Some(200), Phase::Idle);
        let applying = checked(Some(200), Phase::Applying);
        let unreadable: Option<&Status> = None;
        for (now, seen, status, expected, why) in [
            (
                soon,
                Some(100),
                Some(&before),
                EngineFreshness::Waiting,
                "the check has not advanced",
            ),
            (
                soon,
                Some(100),
                Some(&applying),
                EngineFreshness::Waiting,
                "the check advanced but its changes are still being applied",
            ),
            (
                soon,
                Some(100),
                Some(&after),
                EngineFreshness::Checked,
                "the check advanced and nothing is applying",
            ),
            (
                soon,
                None,
                Some(&first),
                EngineFreshness::Checked,
                "a first check ever is an advance",
            ),
            (
                soon,
                Some(100),
                unreadable,
                EngineFreshness::Waiting,
                "an unreadable status waits for the limit",
            ),
            (
                limit,
                Some(100),
                Some(&before),
                EngineFreshness::LimitReached,
                "three seconds pass with no check",
            ),
            (
                limit,
                Some(100),
                Some(&applying),
                EngineFreshness::LimitReached,
                "three seconds pass while applying",
            ),
            (
                limit,
                Some(100),
                unreadable,
                EngineFreshness::LimitReached,
                "three seconds pass with no status",
            ),
        ] {
            assert_eq!(
                engine_freshness(requested, now, seen, status),
                expected,
                "{why}"
            );
        }
    }
}
