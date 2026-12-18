//! Single monotonic launch-preparation budget and cooperative cancellation.

#[cfg(test)]
use std::time::SystemTime;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Upper bound across all preflight and probe stages for one launch.
pub(crate) const TOTAL_PREPARATION_CAP: Duration = Duration::from_secs(30);

const VERSION_HELP_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(test)]
const AUTH_STATUS_TIMEOUT: Duration = Duration::from_secs(5);
const INVENTORY_TIMEOUT: Duration = Duration::from_secs(5);
const OPENCODE_CONFIG_TIMEOUT: Duration = Duration::from_secs(15);

const SMALL_STREAM_LIMIT: usize = 32 * 1_024;
const LARGE_STREAM_LIMIT: usize = 1_024 * 1_024;

/// Per-stage execution time and per-stream byte caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProbeStage {
    /// Version, help, and simple availability checks (2 s, 32 KiB per stream).
    VersionHelp,
    /// Authentication status checks (5 s, 32 KiB per stream).
    #[cfg(test)]
    AuthStatus,
    /// Inventory, model catalog, session discovery, and non-OpenCode instructions (5 s, 1 MiB).
    Inventory,
    /// OpenCode config or isolated plugin execution (15 s, 1 MiB per stream).
    OpenCodeConfig,
}

impl ProbeStage {
    #[must_use]
    pub(crate) const fn timeout(self) -> Duration {
        match self {
            Self::VersionHelp => VERSION_HELP_TIMEOUT,
            #[cfg(test)]
            Self::AuthStatus => AUTH_STATUS_TIMEOUT,
            Self::Inventory => INVENTORY_TIMEOUT,
            Self::OpenCodeConfig => OPENCODE_CONFIG_TIMEOUT,
        }
    }

    #[must_use]
    pub(crate) const fn stream_limit(self) -> usize {
        match self {
            Self::VersionHelp => SMALL_STREAM_LIMIT,
            #[cfg(test)]
            Self::AuthStatus => SMALL_STREAM_LIMIT,
            Self::Inventory | Self::OpenCodeConfig => LARGE_STREAM_LIMIT,
        }
    }
}

/// Immutable copyable deadline bounding one launch preparation and its claim authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Budget {
    end: Instant,
    authority: Instant,
}

impl Budget {
    /// Start a preparation budget clamped to 30 seconds and optional remaining wall-clock authority.
    ///
    /// Returns `None` when zero or negative time remains.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn start(
        now: Instant,
        wall_now: SystemTime,
        authority_wall_end: Option<SystemTime>,
    ) -> Option<Self> {
        let default_end = now.checked_add(TOTAL_PREPARATION_CAP)?;
        let authority = match authority_wall_end {
            None => default_end,
            Some(wall_end) => {
                let remaining = wall_end.duration_since(wall_now).ok()?;
                if remaining.is_zero() {
                    return None;
                }
                now.checked_add(remaining).unwrap_or(default_end)
            }
        };
        let end = default_end.min(authority);
        (end > now).then_some(Self { end, authority })
    }

    /// Start a budget with an explicit monotonic duration from `now`.
    #[must_use]
    pub(crate) fn for_duration(now: Instant, duration: Duration) -> Option<Self> {
        if duration.is_zero() {
            return None;
        }
        let end = now.checked_add(duration.min(TOTAL_PREPARATION_CAP))?;
        Some(Self {
            end,
            authority: end,
        })
    }

    /// Default 30-second budget anchored at the current monotonic instant.
    #[must_use]
    pub(crate) fn default_now() -> Self {
        Self::for_duration(Instant::now(), TOTAL_PREPARATION_CAP)
            .expect("30-second preparation budget fits in Instant")
    }

    /// Reauthorize against a fresh wall-clock sample; only shortens, never extends.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn shorten_authority(
        self,
        now: Instant,
        wall_now: SystemTime,
        authority_wall_end: SystemTime,
    ) -> Option<Self> {
        let remaining = authority_wall_end.duration_since(wall_now).ok()?;
        let candidate = now.checked_add(remaining).unwrap_or(self.authority);
        let authority = self.authority.min(candidate);
        let end = self.end.min(authority);
        (end > now).then_some(Self { end, authority })
    }

    /// Compute the monotonic deadline for the next stage, or `None` when expired.
    #[must_use]
    pub(crate) fn stage_end(self, now: Instant, cap: Duration) -> Option<Instant> {
        let cap_end = now.checked_add(cap).unwrap_or(self.end);
        let stop = self.end.min(self.authority).min(cap_end);
        (stop > now).then_some(stop)
    }

    /// The tighter of the preparation end and authority end.
    #[must_use]
    pub(crate) fn effective_end(self) -> Instant {
        self.end.min(self.authority)
    }
}

/// Cooperative cancellation token shared across probe stages without cloning the budget.
#[derive(Debug, Clone, Default)]
pub(crate) struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    #[must_use]
    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}
