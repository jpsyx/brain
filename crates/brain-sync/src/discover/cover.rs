//! Which segments cover the gap past a cursor: from a head's list, or from a
//! listing of the stream's log read one name at a time (M7.5).

use std::collections::BinaryHeap;

use crate::publish::segment;

/// Segments as `(first, last, key)`.
type Segments = Vec<(u64, u64, String)>;

/// The segments that run without a gap from `cursor + 1` to `last_seq`, or
/// `None` when `segments` do not reach or two of them overlap past the
/// cursor. An overlap means two placements of one sequence; neither is
/// chosen silently (final review I3), not even in the last segment (M7.5
/// review F2): once `last_seq` is reached, any other segment that starts by
/// it is a second placement.
pub(super) fn cover(
    mut segments: Vec<(u64, u64, String)>,
    cursor: u64,
    last_seq: u64,
) -> Option<Vec<(u64, u64, String)>> {
    segments.sort();
    let (out, next) = walk(segments, cursor, last_seq)?;
    (next > last_seq).then_some(out)
}

/// `cover`'s walk over sorted segments: the segments that run without a gap
/// from `cursor + 1`, and the next sequence after them. `None` at a gap, an
/// overlap past the cursor, or a segment that starts by `last_seq` once it
/// is reached.
fn walk(sorted: Segments, cursor: u64, last_seq: u64) -> Option<(Segments, u64)> {
    let mut next = cursor + 1;
    let mut out = Vec::new();
    for (first, last, key) in sorted {
        if next > last_seq {
            if first > last_seq {
                break;
            }
            return None;
        }
        if last < next {
            if last > cursor {
                return None;
            }
            continue;
        }
        if first != next {
            return None;
        }
        next = last + 1;
        out.push((first, last, key));
    }
    Some((out, next))
}

/// The segment names a listing hands over that can cover `cursor + 1` to
/// `last_seq`: each that ends past the cursor and starts by `last_seq`.
/// Every other name is dropped as it is read, so what is kept grows with the
/// gap, never with the stream's history. Dropping them changes nothing
/// [`cover`] decides: it skips a segment that ends by the cursor, and it
/// stops at `last_seq` before it reaches one that starts after it.
pub(super) struct Gap {
    cursor: u64,
    last_seq: u64,
    kept: Vec<(u64, u64, String)>,
}

impl Gap {
    pub const fn new(cursor: u64, last_seq: u64) -> Self {
        Self {
            cursor,
            last_seq,
            kept: Vec::new(),
        }
    }

    pub fn offer(&mut self, key: &str) {
        if let Some((first, last)) = segment::span(key) {
            if last > self.cursor && first <= self.last_seq {
                self.kept.push((first, last, key.to_owned()));
            }
        }
    }

    /// How many names are kept.
    pub fn kept(&self) -> usize {
        self.kept.len()
    }

    /// The segments that cover the gap, as [`cover`] picks them.
    pub fn cover(self) -> Option<Vec<(u64, u64, String)>> {
        cover(self.kept, self.cursor, self.last_seq)
    }
}

/// How many segment names a catch-up keeps at most (M7.6 B10): about 8 MB
/// at about 160 bytes per kept name, whatever the gap or the history.
// Wired into catch-ups in M7.6 Task 6.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const CATCH_UP_WINDOW: usize = 50_000;

/// What a window picks.
// Wired into catch-ups in M7.6 Task 6.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Pick {
    /// The segments to apply, in sequence order from `cursor + 1`.
    pub segments: Vec<(u64, u64, String)>,
    /// They reach `last_seq`: no name was dropped.
    pub reaches: bool,
}

/// The names a listing hands over that can cover `cursor + 1` to `last_seq`
/// (each that ends past the cursor and starts by `last_seq`), at most
/// `capacity` of them: the smallest by `(first, last, key)`, in whatever
/// order the listing hands them over.
// Wired into catch-ups in M7.6 Task 6.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct Window {
    cursor: u64,
    last_seq: u64,
    capacity: usize,
    kept: BinaryHeap<(u64, u64, String)>,
    dropped: bool,
}

// Wired into catch-ups in M7.6 Task 6.
#[cfg_attr(not(test), allow(dead_code))]
impl Window {
    /// # Panics
    ///
    /// When `capacity` is below 2: a window must always apply a segment.
    pub fn new(cursor: u64, last_seq: u64, capacity: usize) -> Self {
        assert!(capacity >= 2, "a window keeps at least two names");
        Self {
            cursor,
            last_seq,
            capacity,
            kept: BinaryHeap::new(),
            dropped: false,
        }
    }

    pub fn offer(&mut self, key: &str) {
        let Some((first, last)) = segment::span(key) else {
            return;
        };
        if last <= self.cursor || first > self.last_seq {
            return;
        }
        let name = (first, last, key.to_owned());
        if self.kept.len() < self.capacity {
            self.kept.push(name);
            return;
        }
        self.dropped = true;
        if self.kept.peek().is_some_and(|largest| name < *largest) {
            self.kept.pop();
            self.kept.push(name);
        }
    }

    /// How many names are kept.
    pub fn kept(&self) -> usize {
        self.kept.len()
    }

    /// No name dropped: exactly what [`cover`] picks. Some dropped: the kept
    /// names walked from `cursor + 1` by `cover`'s rules without having to
    /// reach `last_seq`, every one but the last. Every dropped name starts at
    /// or after the largest kept `first`, so no applied segment overlaps a
    /// name of the listing (spec 2.3). `None` refuses the stream.
    pub fn choose(self) -> Option<Pick> {
        if !self.dropped {
            return cover(self.kept.into_vec(), self.cursor, self.last_seq).map(|segments| Pick {
                segments,
                reaches: true,
            });
        }
        let (mut segments, _) = walk(self.kept.into_sorted_vec(), self.cursor, self.last_seq)?;
        segments.pop();
        Some(Pick {
            segments,
            reaches: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Rng;

    fn seg(first: u64, last: u64) -> (u64, u64, String) {
        (first, last, format!("{first}-{last}"))
    }

    #[test]
    fn cover_picks_the_segments_past_the_cursor() {
        let all = vec![seg(4, 6), seg(1, 3), seg(7, 7)];
        let picked = cover(all.clone(), 3, 7).unwrap();
        assert_eq!(picked, vec![seg(4, 6), seg(7, 7)]);
        assert_eq!(cover(all, 0, 7).unwrap().len(), 3);
    }

    #[test]
    fn cover_refuses_two_segments_over_the_same_sequences() {
        let other = |first: u64, last: u64| (first, last, format!("{first}-{last}-other"));
        assert_eq!(cover(vec![seg(1, 3), other(1, 3), seg(4, 4)], 0, 4), None);
        assert_eq!(cover(vec![seg(1, 3), other(2, 3), seg(4, 4)], 0, 4), None);
        assert_eq!(
            cover(vec![seg(1, 3), other(1, 3), seg(4, 4)], 3, 4),
            Some(vec![seg(4, 4)]),
            "segments already read do not matter"
        );
    }

    #[test]
    fn cover_refuses_an_overlap_in_the_last_segment() {
        let other = |first: u64, last: u64| (first, last, format!("{first}-{last}-other"));
        assert_eq!(cover(vec![seg(4, 6), other(4, 6)], 3, 6), None);
        assert_eq!(cover(vec![seg(4, 6), other(5, 7)], 3, 6), None);
        assert_eq!(cover(vec![seg(1, 3), seg(4, 6), other(6, 6)], 0, 6), None);
        assert_eq!(
            cover(vec![seg(4, 6), seg(7, 9)], 3, 6),
            Some(vec![seg(4, 6)]),
            "a segment past the head is no second placement"
        );
    }

    #[test]
    fn cover_refuses_a_gap_or_a_short_list() {
        assert_eq!(cover(vec![seg(5, 6)], 3, 6), None);
        assert_eq!(cover(vec![seg(4, 5)], 3, 7), None);
    }

    /// A segment key of stream `s` whose hex differs by `variant`.
    fn key(first: u64, last: u64, variant: u8) -> String {
        format!("logs/s/{first:016}-{last:016}.{variant:016x}.jsonl")
    }

    fn gap(cursor: u64, last_seq: u64, keys: &[String]) -> Gap {
        let mut gap = Gap::new(cursor, last_seq);
        for key in keys {
            gap.offer(key);
        }
        gap
    }

    #[test]
    fn a_gap_keeps_only_the_names_that_can_cover_it() {
        let mut keys: Vec<String> = (1..=10_000).map(|seq| key(seq, seq, 0)).collect();
        keys.push("logs/s/notes.txt".to_owned());
        let gap = gap(9_900, 10_000, &keys);
        assert_eq!(gap.kept(), 100);
        let chosen = gap.cover().expect("covered");
        assert_eq!(chosen.len(), 100);
        assert_eq!(chosen[0].0, 9_901);
        assert_eq!(chosen[99].1, 10_000);
    }

    /// `(cursor, last_seq, names)` cases over gaps, overlaps and names past
    /// the head.
    fn cases() -> Vec<(u64, u64, Vec<String>)> {
        vec![
            (
                3,
                7,
                vec![key(1, 3, 0), key(4, 6, 0), key(7, 7, 0), key(8, 9, 0)],
            ),
            (0, 4, vec![key(1, 3, 0), key(1, 3, 1), key(4, 4, 0)]),
            (3, 4, vec![key(1, 3, 0), key(1, 3, 1), key(4, 4, 0)]),
            (3, 6, vec![key(1, 3, 0), key(5, 6, 0), key(7, 9, 0)]),
            (3, 7, vec![key(4, 5, 0), key(8, 9, 0)]),
            (3, 5, vec![key(2, 4, 0), key(5, 5, 0)]),
            (2, 5, vec![key(1, 4, 0), key(5, 8, 0), key(6, 6, 0)]),
            (3, 6, vec![key(4, 6, 0), key(4, 6, 1)]),
            (3, 6, vec![key(4, 6, 0), key(5, 7, 1)]),
            (0, 6, vec![key(1, 3, 0), key(4, 6, 0), key(6, 6, 1)]),
            (3, 6, vec![key(4, 6, 0), key(7, 9, 0)]),
        ]
    }

    #[test]
    fn a_gap_picks_what_cover_picks_from_every_name() {
        for (cursor, last_seq, keys) in cases() {
            let every = keys
                .iter()
                .map(|key| {
                    let (first, last) = segment::span(key).expect("a segment");
                    (first, last, key.clone())
                })
                .collect();
            assert_eq!(
                gap(cursor, last_seq, &keys).cover(),
                cover(every, cursor, last_seq),
                "cursor {cursor}, last {last_seq}: {keys:?}"
            );
        }
    }

    #[test]
    fn a_window_that_drops_nothing_picks_what_cover_picks() {
        for (cursor, last_seq, keys) in cases() {
            let every = keys
                .iter()
                .map(|key| {
                    let (first, last) = segment::span(key).expect("a segment");
                    (first, last, key.clone())
                })
                .collect();
            let mut window = Window::new(cursor, last_seq, CATCH_UP_WINDOW);
            for key in &keys {
                window.offer(key);
            }
            assert_eq!(
                window.choose(),
                cover(every, cursor, last_seq).map(|segments| Pick {
                    segments,
                    reaches: true
                }),
                "cursor {cursor}, last {last_seq}: {keys:?}"
            );
        }
    }

    #[test]
    fn a_window_keeps_at_most_its_capacity() {
        let mut keys: Vec<String> = (1..=10_000).map(|seq| key(seq, seq, 0)).collect();
        Rng::new(7).shuffle(&mut keys);
        let mut window = Window::new(0, 10_000, 100);
        for key in &keys {
            window.offer(key);
            assert!(window.kept() <= 100);
        }
        let pick = window.choose().expect("a valid prefix");
        assert!(!pick.reaches);
        assert_eq!(pick.segments.len(), 99, "all kept but the last");
        assert_eq!(pick.segments[0].0, 1);
        assert_eq!(pick.segments[98].1, 99);
    }

    #[test]
    fn windows_never_apply_an_overlapping_segment() {
        for seed in 1..=300_u64 {
            let mut rng = Rng::new(seed);
            let mut spans = Vec::new();
            let mut next = 1;
            while next <= 120 {
                let last = next + rng.below(4);
                spans.push((next, last, 0_u8));
                next = last + 1;
            }
            let last_seq = next - 1;
            if rng.chance(1, 3) {
                // A second placement of sequences a segment already holds.
                let pick = usize::try_from(rng.below(spans.len() as u64)).expect("an index");
                let (first, last, _) = spans[pick];
                let start = first + rng.below(last - first + 1);
                spans.push((start, (start + rng.below(3)).min(last_seq), 1));
            }
            if rng.chance(1, 3) {
                // A missing segment: a gap.
                let at = usize::try_from(1 + rng.below(spans.len() as u64 - 1)).expect("an index");
                spans.remove(at);
            }
            let mut names: Vec<String> = spans.iter().map(|&(f, l, v)| key(f, l, v)).collect();
            rng.shuffle(&mut names);
            let capacity = usize::try_from(2 + rng.below(12)).expect("a capacity");
            let every: Vec<(u64, u64, String)> = names
                .iter()
                .map(|name| {
                    let (first, last) = segment::span(name).expect("a segment");
                    (first, last, name.clone())
                })
                .collect();
            let whole = cover(every.clone(), 0, last_seq);

            let mut cursor = 0;
            let mut applied: Vec<(u64, u64, String)> = Vec::new();
            let refused = loop {
                let mut window = Window::new(cursor, last_seq, capacity);
                for name in &names {
                    window.offer(name);
                }
                let Some(pick) = window.choose() else {
                    break true;
                };
                assert!(
                    pick.reaches || !pick.segments.is_empty(),
                    "seed {seed}: a window must progress"
                );
                for segment in pick.segments {
                    assert_eq!(segment.0, cursor + 1, "seed {seed}: applied in order");
                    cursor = segment.1;
                    applied.push(segment);
                }
                if pick.reaches {
                    break false;
                }
            };
            match whole {
                Some(segments) => {
                    assert!(!refused, "seed {seed}: a valid stream is applied");
                    assert_eq!(applied, segments, "seed {seed}");
                }
                None => assert!(refused, "seed {seed}: a defect refuses the stream"),
            }
            for (first, last, name) in &applied {
                for (f, l, other) in &every {
                    assert!(
                        other == name || l < first || f > last,
                        "seed {seed}: applied {name} overlaps {other}"
                    );
                }
            }
        }
    }
}
