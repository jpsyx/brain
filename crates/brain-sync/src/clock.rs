//! The engine's only source of the current time.

use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the epoch.
pub trait Clock: Send {
    fn now_ms(&self) -> i64;
}

/// The machine's wall clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        // A clock before 1970 reads as the epoch, one past i64 as its maximum.
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_clock_reads_a_time_after_2025() {
        assert!(SystemClock.now_ms() > 1_735_689_600_000);
    }
}
