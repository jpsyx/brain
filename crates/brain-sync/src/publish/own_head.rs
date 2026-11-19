//! The own-head check: before placing its first segment of a session, the
//! publisher reads its own stream's head. A head ahead of the ledger means
//! the ledger was rolled back (a power loss under `synchronous = NORMAL`, or
//! a restored state directory). Publishing on would reuse sequences readers
//! already consumed, so the ledger moves to a new stream instead.

use std::collections::BTreeSet;
use std::fs;

use anyhow::Context;

use super::head::{Head, LISTED};
use super::remove_if_present;
use crate::engine::Ctx;
use crate::job::finished;
use crate::layout;
use crate::ledger::Ledger;
use crate::remote::JobId;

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
    pub fn in_flight(&self) -> usize {
        usize::from(matches!(self, Self::Fetching(_)))
    }

    /// Advances the check without waiting. True once it is done.
    pub fn poll(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<bool> {
        let key = layout::head(&ctx.ledger.stream());
        let file = ctx.paths.incoming.join(FILE);
        let next = match std::mem::take(self) {
            Self::Checked => Self::Checked,
            Self::Unchecked => {
                if ctx.remote.stat(&key)?.is_some() {
                    Self::Fetching(ctx.remote.start_get(&key, &file)?)
                } else {
                    Self::Checked
                }
            }
            Self::Fetching(job) => {
                if finished(ctx.remote, job, "fetching this stream's head")? {
                    let bytes =
                        fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
                    remove_if_present(&file)?;
                    let head = Head::parse(&bytes).context("reading this stream's head")?;
                    if behind(ctx.ledger, &head)? {
                        ctx.ledger.new_stream()?;
                    }
                    Self::Checked
                } else {
                    Self::Fetching(job)
                }
            }
        };
        *self = next;
        Ok(matches!(self, Self::Checked))
    }
}

/// True when the remote head names a sequence the ledger has not assigned
/// yet, or a segment the ledger does not know it published.
fn behind(ledger: &Ledger, head: &Head) -> anyhow::Result<bool> {
    // One more than a head lists: a segment may be durable before its head.
    let own: BTreeSet<String> = ledger
        .own_segments(LISTED + 1)?
        .into_iter()
        .map(|segment| segment.name)
        .collect();
    Ok(head.last_seq >= ledger.next_seq()?
        || head
            .segments
            .iter()
            .any(|segment| !own.contains(&segment.name)))
}
