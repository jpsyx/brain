//! When the runner captures, polls, reconciles, retries and exits.
//!
//! Pure: every time is a `Duration` since the runner started, and the caller
//! applies one event at a time with [`schedule`]. Durable work lives in the
//! ledger. A new runner starts from [`ScheduleState::new`], never from a saved
//! state.

use std::time::Duration;

/// The longest a change waits for the debounce while edits keep coming.
const CAPTURE_CEILING: Duration = Duration::from_secs(30);
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LAST_RETRY: Duration = Duration::from_secs(300);

/// `(time since the last activity below which, interval)`, then 300 s.
const POLL_TIERS: [(Duration, Duration); 3] = [
    (Duration::from_secs(120), Duration::from_secs(5)),
    (Duration::from_secs(900), Duration::from_secs(15)),
    (Duration::from_secs(3_600), Duration::from_secs(60)),
];
const FAST_POLL: Duration = POLL_TIERS[0].1;
const SLOW_POLL: Duration = Duration::from_secs(300);

/// The configured parts of the schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// Quiet time after the last local change before a capture.
    pub debounce: Duration,
    /// Idle time with no frontend before the runner exits.
    pub idle_exit: Duration,
    /// How often to reconcile while a frontend is alive.
    pub reconcile_every: Duration,
    /// The wait after a first failed pass. It doubles with each further
    /// failure, to at most 300 s (M4.2: shorter in tests).
    pub retry: Duration,
}

impl Timing {
    /// Production timing: exit after 60 s idle, reconcile every 60 min, and
    /// retry 5 s after a first failure.
    #[must_use]
    pub const fn new(debounce: Duration) -> Self {
        Self {
            debounce,
            idle_exit: Duration::from_secs(60),
            reconcile_every: Duration::from_secs(3_600),
            retry: FIRST_RETRY,
        }
    }
}

/// What happened, and when. `jitter` is a random duration the caller draws.
/// The scheduler caps it at a tenth of the interval it is added to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleEvent {
    /// The runner took the lock. Asks for a reconcile and a poll at once.
    RunnerStarted { now: Duration },
    /// A watcher hint or a hinted request path. Activity.
    LocalChange { now: Duration },
    /// A durable request was seen. Capture is due at once, and a reconcile
    /// too when `reconcile` (an explicit sync or repair). Activity.
    Requested { now: Duration, reconcile: bool },
    /// The number of live frontends. Rising from zero is activity.
    Frontends { now: Duration, count: usize },
    /// The watcher dropped events. Asks for a reconcile.
    Overflow { now: Duration },
    /// A poll of the remote finished. Finding changes is activity.
    Polled {
        now: Duration,
        remote_changes: bool,
        jitter: Duration,
    },
    /// The runner handed the engine the due capture, and a reconcile when
    /// `reconcile`. Starts a pass, or joins the running one.
    PassStarted { now: Duration, reconcile: bool },
    /// The engine settled. Resets the retry backoff.
    PassFinished { now: Duration },
    /// A step failed. Backs off, and gives the running pass's work back.
    PassFailed { now: Duration, jitter: Duration },
    /// A discover cycle failed while the rest of the step went on (M5.2).
    /// Backs off the poll only: capture and publish do not wait for it.
    PollFailed { now: Duration, jitter: Duration },
}

/// Work waiting for a pass, or taken by the running one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Demand {
    /// First and last unprocessed local change.
    changes: Option<(Duration, Duration)>,
    requested: bool,
    reconcile: bool,
}

impl Demand {
    fn merge(self, other: Self) -> Self {
        let changes = match (self.changes, other.changes) {
            (Some((first, last)), Some((other_first, other_last))) => {
                Some((first.min(other_first), last.max(other_last)))
            }
            (one, other) => one.or(other),
        };
        Self {
            changes,
            requested: self.requested || other.requested,
            reconcile: self.reconcile || other.reconcile,
        }
    }

    const fn is_empty(&self) -> bool {
        self.changes.is_none() && !self.requested && !self.reconcile
    }
}

/// The runner's timers. Immutable: [`schedule`] returns the next state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduleState {
    timing: Timing,
    pending: Demand,
    /// `Some` while a pass runs.
    active: Option<Demand>,
    next_poll: Duration,
    last_activity: Option<Duration>,
    last_reconcile: Option<Duration>,
    frontends: usize,
    /// When the exit conditions last changed.
    quiet_since: Duration,
    failures: u32,
    retry_at: Option<Duration>,
    /// Discover cycles that failed in a row, and the earliest the next poll
    /// may run (M5.2). Activity never pulls the poll before it.
    poll_failures: u32,
    poll_floor: Option<Duration>,
}

impl ScheduleState {
    /// Nothing pending, no activity yet, and a poll due at once.
    #[must_use]
    pub const fn new(timing: Timing) -> Self {
        Self {
            timing,
            pending: Demand {
                changes: None,
                requested: false,
                reconcile: false,
            },
            active: None,
            next_poll: Duration::ZERO,
            last_activity: None,
            last_reconcile: None,
            frontends: 0,
            quiet_since: Duration::ZERO,
            failures: 0,
            retry_at: None,
            poll_failures: 0,
            poll_floor: None,
        }
    }

    /// Unprocessed changes or a request are due for capture.
    #[must_use]
    pub fn capture_due(&self, now: Duration) -> bool {
        self.capture_at().is_some_and(|at| now >= at)
    }

    /// The remote is due for a poll.
    #[must_use]
    pub fn poll_due(&self, now: Duration) -> bool {
        now >= self.poll_at()
    }

    /// A full stat-only reconcile is due.
    #[must_use]
    pub fn reconcile_due(&self, now: Duration) -> bool {
        self.reconcile_at().is_some_and(|at| now >= at)
    }

    /// Nothing is pending, running or open, and has not been for the idle time.
    #[must_use]
    pub fn exit_due(&self, now: Duration) -> bool {
        self.exit_at().is_some_and(|at| now >= at)
    }

    /// When work may start again after a failed pass. `None` once a pass
    /// succeeds.
    #[must_use]
    pub const fn retry_at(&self) -> Option<Duration> {
        self.retry_at
    }

    /// The earliest the next poll may run after a failed one. `None` once
    /// a poll succeeds.
    #[must_use]
    pub const fn poll_retry_at(&self) -> Option<Duration> {
        self.poll_floor
    }

    /// The time from `now` until the earliest deadline. Zero when one is due.
    #[must_use]
    pub fn next_wake(&self, now: Duration) -> Duration {
        [self.capture_at(), self.reconcile_at(), self.exit_at()]
            .into_iter()
            .flatten()
            .fold(self.poll_at(), Duration::min)
            .saturating_sub(now)
    }

    /// No work starts before a pending retry time.
    fn floor(&self) -> Duration {
        self.retry_at.unwrap_or_default()
    }

    fn capture_at(&self) -> Option<Duration> {
        let at = if self.pending.requested {
            Duration::ZERO
        } else {
            let (first, last) = self.pending.changes?;
            last.saturating_add(self.timing.debounce)
                .min(first.saturating_add(CAPTURE_CEILING))
        };
        Some(at.max(self.floor()))
    }

    fn poll_at(&self) -> Duration {
        self.next_poll.max(self.floor())
    }

    fn reconcile_at(&self) -> Option<Duration> {
        let at = if self.pending.reconcile {
            Duration::ZERO
        } else if self.frontends > 0 {
            self.last_reconcile.map_or(Duration::ZERO, |last| {
                last.saturating_add(self.timing.reconcile_every)
            })
        } else {
            return None;
        };
        Some(at.max(self.floor()))
    }

    fn exit_at(&self) -> Option<Duration> {
        let busy = self.frontends > 0 || self.active.is_some() || !self.pending.is_empty();
        (!busy).then(|| self.quiet_since.saturating_add(self.timing.idle_exit))
    }

    fn activity(&mut self, now: Duration) {
        self.last_activity = Some(now);
        self.next_poll = self
            .next_poll
            .min(now.saturating_add(FAST_POLL))
            .max(self.poll_floor.unwrap_or_default());
        self.quiet_since = now;
    }

    fn poll_interval(&self, now: Duration) -> Duration {
        let since = self
            .last_activity
            .map_or(Duration::MAX, |activity| now.saturating_sub(activity));
        POLL_TIERS
            .iter()
            .find(|(below, _)| since < *below)
            .map_or(SLOW_POLL, |(_, interval)| *interval)
    }

    fn retry_delay(&self) -> Duration {
        self.backoff(self.failures)
    }

    /// The wait after `failures` failures in a row: the first retry,
    /// doubling, to at most 300 s.
    fn backoff(&self, failures: u32) -> Duration {
        let doublings = failures.saturating_sub(1).min(16);
        self.timing
            .retry
            .saturating_mul(1 << doublings)
            .min(LAST_RETRY)
    }
}

/// The state after `event`. Events must arrive in time order.
#[must_use]
pub fn schedule(state: &ScheduleState, event: ScheduleEvent) -> ScheduleState {
    let mut next = *state;
    match event {
        ScheduleEvent::RunnerStarted { now } => {
            next.pending.reconcile = true;
            next.next_poll = next.next_poll.min(now);
            next.quiet_since = now;
        }
        ScheduleEvent::LocalChange { now } => {
            let first = next.pending.changes.map_or(now, |(first, _)| first);
            next.pending.changes = Some((first, now));
            next.activity(now);
        }
        ScheduleEvent::Requested { now, reconcile } => {
            next.pending.requested = true;
            next.pending.reconcile |= reconcile;
            next.activity(now);
        }
        ScheduleEvent::Frontends { now, count } => {
            if next.frontends == 0 && count > 0 {
                next.activity(now);
            } else if next.frontends != count {
                next.quiet_since = now;
            }
            next.frontends = count;
        }
        ScheduleEvent::Overflow { now } => {
            next.pending.reconcile = true;
            next.quiet_since = now;
        }
        ScheduleEvent::Polled {
            now,
            remote_changes,
            jitter,
        } => {
            next.poll_failures = 0;
            next.poll_floor = None;
            if remote_changes {
                next.activity(now);
            }
            let interval = next.poll_interval(now);
            next.next_poll = now
                .saturating_add(interval)
                .saturating_add(jitter.min(interval / 10));
        }
        ScheduleEvent::PassStarted { now, reconcile } => {
            let mut taken = Demand {
                changes: next.pending.changes.take(),
                requested: std::mem::take(&mut next.pending.requested),
                reconcile: false,
            };
            if reconcile {
                next.pending.reconcile = false;
                next.last_reconcile = Some(now);
                taken.reconcile = true;
            }
            next.active = Some(next.active.unwrap_or_default().merge(taken));
            next.quiet_since = now;
        }
        ScheduleEvent::PollFailed { now, jitter } => {
            next.poll_failures = next.poll_failures.saturating_add(1);
            let delay = next.backoff(next.poll_failures);
            let at = now
                .saturating_add(delay)
                .saturating_add(jitter.min(delay / 10));
            next.next_poll = at;
            next.poll_floor = Some(at);
        }
        ScheduleEvent::PassFinished { now } => {
            next.failures = 0;
            next.retry_at = None;
            if next.active.take().is_some() {
                next.quiet_since = now;
            }
        }
        ScheduleEvent::PassFailed { now, jitter } => {
            next.failures = next.failures.saturating_add(1);
            let delay = next.retry_delay();
            next.retry_at = Some(
                now.saturating_add(delay)
                    .saturating_add(jitter.min(delay / 10)),
            );
            if let Some(active) = next.active.take() {
                next.pending = next.pending.merge(active);
                next.quiet_since = now;
            }
        }
    }
    next
}
