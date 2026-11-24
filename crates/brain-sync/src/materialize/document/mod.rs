//! Guarded document writes (plan unit M3.2, contracts 5.3 and 5.9). A
//! document whose desired cells differ from its cells on disk is written
//! through its adapter, under the adapter's own lock:
//!
//! 1. Inside `decide(current)`, the cells the adapter just read are diffed
//!    against `disk` and recorded as local mutations, exactly as capture
//!    would, so a save made since capture last looked is never lost (R4).
//!    The desired cells are recomputed and journaled with the file's
//!    fingerprint, then returned.
//! 2. The adapter writes atomically and applies its domain rules.
//! 3. Any written cell that differs from what `decide` returned is an edit
//!    the domain rules made: recorded as a local mutation observing every
//!    candidate. In one transaction `disk` is the written cells, `shown`
//!    every candidate, the entry is refreshed, the document is clean and its
//!    journal row is gone.
//!
//! A crash between 2 and 3 leaves the journal row. Recovery finishes the
//! write when the file's fingerprint changed, and drops the row when it did
//! not. No lock of the engine is held and no network call is made while the
//! adapter holds its lock.

mod recover;
mod safety;
mod write;

use std::collections::BTreeMap;

use super::Applied;
use super::install::protected;
use crate::capture::holding;
use crate::engine::Ctx;
use crate::ledger::PendingKind;
use crate::model::RelPath;
use crate::resolve;
use crate::table::adapter_for;
use crate::testing::Crashed;
use safety::Unsafe;
use write::{Written, write};

pub(super) use recover::recover;

/// Why a queued document is not written now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    /// Its file does not parse: tried again once capture clears the row.
    Invalid,
    /// Writing would record tombstones the delete guard holds: tried again
    /// once the guard releases them.
    Guard,
    /// Protected, or an unsafe path: tried again on every pump.
    Other,
    /// The write failed. Its `unreadable` row is the write's own, so the
    /// path check does not wait on it: tried again on every pump.
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wait {
    Check,
    Blocked(Block),
    /// The store's lock was busy: the step does not settle until it is
    /// written.
    Busy,
}

/// The documents materialize may need to write.
#[derive(Default)]
pub(super) struct Documents {
    queued: BTreeMap<RelPath, Wait>,
    /// Documents the last pump did not look at because a store was busy.
    deferred: usize,
}

impl Documents {
    /// Documents with a newly dirty target are looked at again.
    pub fn add(&mut self, docs: impl IntoIterator<Item = RelPath>) {
        for doc in docs {
            self.queued.insert(doc, Wait::Check);
        }
    }

    /// Documents whose store was busy, or that waited behind a busy store.
    pub fn waiting(&self) -> usize {
        self.deferred
            + self
                .queued
                .values()
                .filter(|wait| **wait == Wait::Busy)
                .count()
    }

    /// Writes every queued document that needs it and can be written. The
    /// engine cannot tell which adapters share a store lock, and each wait
    /// for a busy one is bounded (30 s for Brain's): after the first `Busy`
    /// the pump looks at no other document, so a step waits at most one
    /// bound. Those left over stay queued and keep the step unsettled.
    /// Documents whose store was busy last time come last, so one stuck
    /// store never holds back another's documents.
    pub fn pump(&mut self, ctx: &mut Ctx<'_>, done: &mut Applied) -> anyhow::Result<()> {
        let held = holding(ctx.ledger)?;
        let mut queued: Vec<(RelPath, Wait)> =
            self.queued.iter().map(|(p, w)| (p.clone(), *w)).collect();
        queued.sort_by_key(|(_, wait)| *wait == Wait::Busy);
        self.deferred = 0;
        let mut busy = false;
        for (doc, wait) in queued {
            let still = match wait {
                Wait::Blocked(Block::Invalid) => invalid(ctx, &doc)?,
                Wait::Blocked(Block::Guard) => held,
                Wait::Blocked(Block::Other | Block::Failed) | Wait::Check | Wait::Busy => false,
            };
            if still {
                continue;
            }
            if busy {
                self.deferred += usize::from(wait != Wait::Busy);
                continue;
            }
            let failed = wait == Wait::Blocked(Block::Failed);
            match one(ctx, &doc, failed, done)? {
                Some(next) => {
                    busy = next == Wait::Busy;
                    self.queued.insert(doc, next)
                }
                None => self.queued.remove(&doc),
            };
        }
        Ok(())
    }
}

/// Looks at one queued document. `None` when it leaves the queue. `failed`:
/// its last write failed, and the `unreadable` row at its path is that
/// failure's.
fn one(
    ctx: &mut Ctx<'_>,
    doc: &RelPath,
    failed: bool,
    done: &mut Applied,
) -> anyhow::Result<Option<Wait>> {
    let Some(adapter) = adapter_for(ctx.adapters, doc) else {
        return Ok(None);
    };
    if !resolve::document(ctx.ledger, doc)? {
        return Ok(None);
    }
    let now = ctx.clock.now_ms();
    if protected(ctx, doc, now)? {
        let why = "an editor has this file open";
        ctx.ledger
            .set_pending(doc.as_str(), PendingKind::Protected, why, now)?;
        return Ok(Some(Wait::Blocked(Block::Other)));
    }
    if invalid(ctx, doc)? {
        return Ok(Some(Wait::Blocked(Block::Invalid)));
    }
    match safety::check(ctx, doc, failed)? {
        Some(Unsafe::Problem { path, kind, detail }) => {
            ctx.ledger.set_pending(&path, kind, &detail, now)?;
            return Ok(Some(Wait::Blocked(Block::Other)));
        }
        Some(Unsafe::Wait) => return Ok(Some(Wait::Blocked(Block::Other))),
        None => {}
    }
    match write(ctx, adapter, doc) {
        Ok(Written::Applied { recheck }) => {
            let cleared = [PendingKind::Unreadable, PendingKind::Protected];
            ctx.ledger.clear_pending(doc.as_str(), &cleared)?;
            done.applied.push(doc.clone());
            if recheck {
                done.hints.push(doc.clone());
            }
            Ok(None)
        }
        Ok(Written::Guard) => {
            done.hints.push(doc.clone());
            Ok(Some(Wait::Blocked(Block::Guard)))
        }
        Ok(Written::Invalid(why)) => {
            ctx.ledger
                .set_pending(doc.as_str(), PendingKind::InvalidTable, &why, now)?;
            Ok(Some(Wait::Blocked(Block::Invalid)))
        }
        Ok(Written::Busy) => Ok(Some(Wait::Busy)),
        // Looked at again on the next pump, which reports why.
        Ok(Written::Moved) => Ok(Some(Wait::Blocked(Block::Other))),
        Err(error) if error.is::<Crashed>() => Err(error),
        Err(error) => {
            let detail = format!("writing the table: {error:#}");
            ctx.ledger
                .set_pending(doc.as_str(), PendingKind::Unreadable, &detail, now)?;
            Ok(Some(Wait::Blocked(Block::Failed)))
        }
    }
}

fn invalid(ctx: &Ctx<'_>, doc: &RelPath) -> anyhow::Result<bool> {
    Ok(ctx
        .ledger
        .pending_at(doc.as_str())?
        .contains(&PendingKind::InvalidTable))
}
