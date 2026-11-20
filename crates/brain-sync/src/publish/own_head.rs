//! The own-head check: before placing its first segment of a session, the
//! publisher reads its own stream's head. A head ahead of the ledger means
//! the ledger was rolled back (a power loss under `synchronous = NORMAL`, or
//! a restored state directory). Publishing on would reuse sequences readers
//! already consumed, so the ledger moves to a new stream instead.

use std::fs;

use anyhow::Context;

use super::head::Head;
use super::remove_if_present;
use crate::engine::Ctx;
use crate::layout;
use crate::ledger::Ledger;
use crate::remote::JobId;
use crate::transfer::{Poll, Slot};

/// The local file this stream's head is fetched to.
const FILE: &str = "own-head.json";

#[derive(Debug, Default)]
pub(super) enum OwnHead {
    #[default]
    Unchecked,
    Fetching(JobId),
    Checked,
}

impl OwnHead {
    pub const fn in_flight(&self) -> usize {
        if matches!(self, Self::Fetching(_)) {
            1
        } else {
            0
        }
    }

    /// Advances the check without waiting. True once it is done.
    pub fn poll(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<bool> {
        let key = layout::head(&ctx.ledger.stream());
        let file = ctx.paths.incoming.join(FILE);
        let next = match std::mem::take(self) {
            Self::Checked => Self::Checked,
            Self::Unchecked => {
                if !ctx.transfers.free(Slot::ControlDown) {
                    ctx.transfers.want(Slot::ControlDown);
                    Self::Unchecked
                } else if ctx.remote.stat(&key)?.is_some() {
                    let job = ctx.transfers.start(
                        ctx.remote,
                        Slot::ControlDown,
                        key.clone(),
                        None,
                        |remote| remote.start_get(&key, &file),
                    )?;
                    job.map_or(Self::Unchecked, Self::Fetching)
                } else {
                    Self::Checked
                }
            }
            Self::Fetching(job) => match ctx.transfers.poll(ctx.remote, job) {
                Poll::Done => {
                    let bytes =
                        fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
                    remove_if_present(&file)?;
                    let head = Head::parse(&bytes).context("reading this stream's head")?;
                    if behind(ctx.ledger, &head)? {
                        ctx.ledger.new_stream()?;
                    }
                    Self::Checked
                }
                Poll::Running => Self::Fetching(job),
                Poll::Lost => Self::Unchecked,
                Poll::Failed(error) => return Err(error),
            },
        };
        *self = next;
        Ok(matches!(self, Self::Checked))
    }
}

/// True when the remote head names a sequence the ledger has not assigned
/// yet, or a segment the ledger does not know it published.
fn behind(ledger: &Ledger, head: &Head) -> anyhow::Result<bool> {
    if head.last_seq >= ledger.next_seq()? {
        return Ok(true);
    }
    // Looked up by name: every segment of a placement is durable before the
    // head that follows it, so the ledger may know more than the head lists.
    for segment in &head.segments {
        if !ledger.has_own_segment(&segment.name)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::{OwnSegment, Placement};
    use crate::model::{Value, WorkspaceId, seal};
    use crate::publish::head::SegmentRef;
    use crate::testing::{edit, file};

    /// A ledger whose stream published `count` one-revision segments.
    fn published(dir: &std::path::Path, count: u64) -> Ledger {
        let workspace = WorkspaceId(uuid::Uuid::from_u128(1));
        let mut ledger = Ledger::open(dir, workspace, "hw").unwrap();
        for seq in 1..=count {
            let mutation = edit(file(&format!("n{seq}.md")), Value::Present, &[], 1);
            let revision = seal(ledger.replica(), "member", 1, vec![mutation]).unwrap();
            ledger.record_local(&revision).unwrap();
            let name = format!("s{seq}");
            ledger
                .place(&[Placement {
                    segment: name.clone(),
                    revisions: vec![(revision.id, seq)],
                }])
                .unwrap();
            ledger
                .add_own_segment(&OwnSegment {
                    first: seq,
                    last: seq,
                    name,
                })
                .unwrap();
        }
        ledger
    }

    fn head(ledger: &Ledger, segments: std::ops::RangeInclusive<u64>) -> Head {
        Head {
            stream: ledger.stream(),
            replica: ledger.replica(),
            last_seq: *segments.end(),
            segments: segments
                .map(|seq| SegmentRef {
                    first: seq,
                    last: seq,
                    name: format!("s{seq}"),
                })
                .collect(),
        }
    }

    #[test]
    fn a_head_behind_a_placement_of_several_segments_is_not_ahead() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = published(dir.path(), 66);
        assert!(!behind(&ledger, &head(&ledger, 1..=64)).unwrap());
    }

    #[test]
    fn a_head_naming_an_unknown_segment_or_sequence_is_ahead() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = published(dir.path(), 3);
        assert!(behind(&ledger, &head(&ledger, 1..=4)).unwrap());
        let mut renamed = head(&ledger, 1..=2);
        renamed.segments[0].name = "elsewhere".to_owned();
        assert!(behind(&ledger, &renamed).unwrap());
    }
}
