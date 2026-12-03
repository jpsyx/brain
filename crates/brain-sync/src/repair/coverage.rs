//! The sequences a stream's segments cover, merged into disjoint ranges as a
//! listing hands its names over (M7.6 B11): one entry per covered fragment,
//! never the whole listing.

use std::collections::BTreeMap;

use crate::publish::segment;

// used from M7.6 Task 10
#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct Coverage {
    bound: u64,
    /// Disjoint covered ranges within `1..=bound`, `first -> last`.
    covered: BTreeMap<u64, u64>,
}

// used from M7.6 Task 10
#[cfg_attr(not(test), allow(dead_code))]
impl Coverage {
    pub const fn new(bound: u64) -> Self {
        Self {
            bound,
            covered: BTreeMap::new(),
        }
    }

    /// Adds a segment name's `(first, last)`, clipped to `1..=bound`. Other
    /// names are ignored.
    pub fn offer(&mut self, key: &str) {
        let Some((first, last)) = segment::span(key) else {
            return;
        };
        let (mut first, mut last) = (first.max(1), last.min(self.bound));
        if first > last {
            return;
        }
        while let Some((&start, &end)) = self.covered.range(..=last.saturating_add(1)).next_back() {
            if end.saturating_add(1) < first {
                break;
            }
            self.covered.remove(&start);
            first = first.min(start);
            last = last.max(end);
        }
        self.covered.insert(first, last);
    }

    /// How many disjoint ranges are held.
    pub fn fragments(&self) -> usize {
        self.covered.len()
    }

    /// The sequences from 1 to `bound` that nothing covers, as ranges.
    pub fn gaps(&self) -> Vec<(u64, u64)> {
        let mut out = Vec::new();
        let mut next = 1;
        for (&start, &end) in &self.covered {
            if start > next {
                out.push((next, start - 1));
            }
            next = end + 1;
        }
        if next <= self.bound {
            out.push((next, self.bound));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repair::streams::gaps;
    use crate::testing::Rng;

    fn key(first: u64, last: u64) -> String {
        format!(
            "logs/s/{first:016}-{last:016}.{:016x}.jsonl",
            first * 31 + last
        )
    }

    #[test]
    fn coverage_equals_gaps_in_any_order() {
        for seed in 1..=500_u64 {
            let mut rng = Rng::new(seed);
            let bound = rng.below(60);
            let ranges: Vec<(u64, u64)> = (0..rng.below(12))
                .map(|_| {
                    let first = 1 + rng.below(70);
                    (first, first + rng.below(8))
                })
                .collect();
            let expected = gaps(ranges.clone(), bound);
            let mut keys: Vec<String> = ranges.iter().map(|&(f, l)| key(f, l)).collect();

            keys.sort();
            let mut sorted = Coverage::new(bound);
            for key in &keys {
                sorted.offer(key);
                assert!(
                    sorted.fragments() <= expected.len() + 1,
                    "seed {seed}: sorted input holds at most gaps plus one ranges"
                );
            }
            assert_eq!(
                sorted.gaps(),
                expected,
                "seed {seed}: {ranges:?} to {bound}"
            );

            rng.shuffle(&mut keys);
            let mut shuffled = Coverage::new(bound);
            for key in &keys {
                shuffled.offer(key);
            }
            assert_eq!(shuffled.gaps(), expected, "seed {seed}, shuffled");
        }
    }
}
