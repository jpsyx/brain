//! Which segments cover the gap past a cursor: from a head's list, or from a
//! listing of the stream's log read one name at a time (M7.5).

use crate::publish::segment;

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
    let mut next = cursor + 1;
    let mut out = Vec::new();
    for (first, last, key) in segments {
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
    (next > last_seq).then_some(out)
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

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_gap_picks_what_cover_picks_from_every_name() {
        let cases: Vec<(u64, u64, Vec<String>)> = vec![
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
        ];
        for (cursor, last_seq, keys) in cases {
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
}
