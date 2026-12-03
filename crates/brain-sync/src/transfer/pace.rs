//! Poll intervals: a running job is polled at the next step, then at
//! intervals doubling to a cap that depends on its slot.

use std::time::{Duration, Instant};

use super::{Running, Slot};

const FIRST_SHORT_INTERVAL: Duration = Duration::from_millis(25);
const MAX_SHORT_INTERVAL: Duration = Duration::from_millis(100);
const FIRST_LARGE_INTERVAL: Duration = Duration::from_millis(50);
const MAX_LARGE_INTERVAL: Duration = Duration::from_secs(1);

impl Running {
    /// Polls again after the slot's next interval.
    pub(super) fn pace(&mut self, slot: Slot, now: Instant) {
        self.interval = next_interval(slot, self.interval);
        self.next_poll = now + self.interval;
    }
}

/// How long to wait after a poll that found the job running.
///
/// Control and small slots carry short jobs (tens of milliseconds to a couple
/// of seconds), so capping their poll interval at 100 ms avoids adding
/// hundreds of milliseconds of overshoot after a job finishes. Large slots and
/// legacy listings back off to 1 s so long transfers do not accumulate daemon
/// job entries.
fn next_interval(slot: Slot, previous: Duration) -> Duration {
    let (first, max) = match slot {
        Slot::ControlUp | Slot::ControlDown | Slot::SmallUp | Slot::SmallDown => {
            (FIRST_SHORT_INTERVAL, MAX_SHORT_INTERVAL)
        }
        Slot::LargeUp | Slot::LargeDown | Slot::Listing => {
            (FIRST_LARGE_INTERVAL, MAX_LARGE_INTERVAL)
        }
    };
    if previous.is_zero() {
        first
    } else {
        (previous * 2).min(max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_slots_cap_poll_interval_at_100_ms_while_large_slots_back_off_to_1_s() {
        let step = |slot: Slot, n: usize| {
            let mut interval = Duration::ZERO;
            let mut out = Vec::new();
            for _ in 0..n {
                interval = next_interval(slot, interval);
                out.push(interval.as_millis());
            }
            out
        };
        assert_eq!(step(Slot::ControlUp, 5), vec![25, 50, 100, 100, 100]);
        assert_eq!(step(Slot::SmallUp, 5), vec![25, 50, 100, 100, 100]);
        assert_eq!(step(Slot::ControlDown, 5), vec![25, 50, 100, 100, 100]);
        assert_eq!(step(Slot::SmallDown, 5), vec![25, 50, 100, 100, 100]);
        assert_eq!(
            step(Slot::LargeUp, 7),
            vec![50, 100, 200, 400, 800, 1_000, 1_000]
        );
        assert_eq!(
            step(Slot::LargeDown, 7),
            vec![50, 100, 200, 400, 800, 1_000, 1_000]
        );
        assert_eq!(
            step(Slot::Listing, 7),
            vec![50, 100, 200, 400, 800, 1_000, 1_000]
        );
    }
}
