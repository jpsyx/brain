//! Per-object retry delays: a failed blob job waits before its objects are
//! tried again, 1 s, then doubling to at most 60 s, per object, on the
//! engine's clock.

use super::Transfers;

const FIRST_RETRY_MS: i64 = 1_000;
const MAX_RETRY_MS: i64 = 60_000;

#[derive(Clone, Copy, Debug)]
pub(super) struct Retry {
    failures: u32,
    at_ms: i64,
}

impl Transfers {
    /// When `object`, waiting after a failed transfer, may be tried again.
    pub fn retry_at(&self, object: &str) -> Option<i64> {
        self.retries.get(object).map(|retry| retry.at_ms)
    }

    /// False while `object` waits after a failed transfer.
    pub fn may_start(&self, object: &str, now_ms: i64) -> bool {
        self.retries
            .get(object)
            .is_none_or(|retry| now_ms >= retry.at_ms)
    }

    /// The transfer of these objects failed: each waits before it is tried
    /// again.
    pub fn failed<'a>(&mut self, objects: impl IntoIterator<Item = &'a str>, now_ms: i64) {
        for object in objects {
            let failures = self
                .retries
                .get(object)
                .map_or(1, |retry| retry.failures.saturating_add(1));
            let delay_ms = retry_delay_ms(failures);
            let at_ms = now_ms.saturating_add(delay_ms);
            self.log(&format!(
                "brain-sync transfer: {object} failed {failures} time(s); retrying after {delay_ms} ms"
            ));
            self.retries
                .insert(object.to_owned(), Retry { failures, at_ms });
        }
    }

    /// These objects moved: their next failure waits the shortest time again.
    pub fn succeeded<'a>(&mut self, objects: impl IntoIterator<Item = &'a str>) {
        for object in objects {
            self.retries.remove(object);
        }
    }
}

/// How long an object waits after its `failures`-th failed transfer.
fn retry_delay_ms(failures: u32) -> i64 {
    let doublings = failures.saturating_sub(1).min(16);
    (FIRST_RETRY_MS << doublings).min(MAX_RETRY_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retry_waits_one_second_then_doubles_to_a_minute() {
        let delays: Vec<i64> = (1..=8).map(retry_delay_ms).collect();
        assert_eq!(
            delays,
            vec![1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 60_000, 60_000]
        );
        assert_eq!(retry_delay_ms(u32::MAX), 60_000);
    }

    #[test]
    fn an_object_waits_after_each_failure_until_it_moves() {
        let mut transfers = Transfers::new(1024);
        assert!(transfers.may_start("a", 0));
        transfers.failed(["a"], 0);
        assert!(!transfers.may_start("a", 999));
        assert!(transfers.may_start("a", 1_000));
        assert!(transfers.may_start("b", 0), "per object");
        transfers.failed(["a"], 1_000);
        assert!(!transfers.may_start("a", 2_999));
        assert!(transfers.may_start("a", 3_000));
        transfers.succeeded(["a"]);
        transfers.failed(["a"], 5_000);
        assert!(transfers.may_start("a", 6_000));
    }
}
