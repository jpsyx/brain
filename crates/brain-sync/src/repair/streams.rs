//! Listing `heads/`, and each stream's log checked for sequences its
//! segments do not cover.

use std::collections::VecDeque;

use super::Repair;
use super::own_head::last_durable;
use crate::engine::Ctx;
use crate::model::StreamId;

impl Repair {
    pub(super) fn check_stream(
        &mut self,
        ctx: &Ctx<'_>,
        stream: StreamId,
        bound: u64,
    ) -> anyhow::Result<()> {
        self.report.streams += 1;
        let ranges: Vec<(u64, u64)> = ctx
            .remote
            .list(&format!("logs/{stream}"))?
            .iter()
            .filter_map(|entry| segment_range(&entry.key))
            .collect();
        for (first, last) in gaps(ranges, bound) {
            self.report
                .gaps
                .push(format!("stream {stream}: sequences {first} to {last}"));
        }
        Ok(())
    }
}

/// Lists `heads/`: every stream, with the last sequence this Mac knows of
/// it.
pub(super) fn streams(ctx: &Ctx<'_>) -> anyhow::Result<VecDeque<(StreamId, u64)>> {
    let own = ctx.ledger.stream();
    let mut out = VecDeque::new();
    for entry in ctx.remote.list("heads")? {
        let Some(stream) = entry
            .key
            .strip_prefix("heads/")
            .and_then(|name| name.strip_suffix(".json"))
            .and_then(|name| name.parse::<StreamId>().ok())
        else {
            continue;
        };
        let bound = if stream == own {
            last_durable(ctx)?
        } else {
            ctx.ledger.cursor(stream)?.map_or(0, |cursor| cursor.seq)
        };
        out.push_back((stream, bound));
    }
    Ok(out)
}

/// `(first, last)` of a segment key, `logs/<stream>/<first>-<last>.<hex>.jsonl`.
fn segment_range(key: &str) -> Option<(u64, u64)> {
    let name = key.rsplit('/').next()?;
    let (range, _) = name.split_once('.')?;
    let (first, last) = range.split_once('-')?;
    Some((first.parse().ok()?, last.parse().ok()?))
}

/// The sequences from 1 to `bound` that no range covers, as ranges.
pub(super) fn gaps(mut ranges: Vec<(u64, u64)>, bound: u64) -> Vec<(u64, u64)> {
    ranges.sort_unstable();
    let mut out = Vec::new();
    let mut next = 1;
    for (first, last) in ranges {
        if next > bound {
            break;
        }
        if first > next {
            out.push((next, (first - 1).min(bound)));
        }
        next = next.max(last.saturating_add(1));
    }
    if next <= bound {
        out.push((next, bound));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_name_every_uncovered_sequence_up_to_the_bound() {
        assert_eq!(gaps(vec![(1, 3), (4, 9)], 9), vec![]);
        assert_eq!(gaps(vec![(4, 9), (1, 2)], 9), vec![(3, 3)]);
        assert_eq!(gaps(vec![(1, 2)], 5), vec![(3, 5)]);
        assert_eq!(gaps(vec![(3, 4), (8, 9)], 6), vec![(1, 2), (5, 6)]);
        assert_eq!(gaps(Vec::new(), 0), vec![]);
        assert_eq!(gaps(vec![(1, 2)], 0), vec![], "nothing known, nothing owed");
    }

    #[test]
    fn a_segment_key_names_its_range() {
        assert_eq!(
            segment_range("logs/s/0000000000000040-0000000000000042.5891b5b522d5df08.jsonl"),
            Some((40, 42))
        );
        assert_eq!(segment_range("logs/s/stray.txt"), None);
    }
}
