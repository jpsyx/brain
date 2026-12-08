//! The materialize pump (design 4.5, plan units M1.6, M2.4 and M2.5): fetch
//! and verify the winner's blob in the small or large download slot,
//! revalidate the path against the index, and install it by guarded
//! exchange (see `install`).
//!
//! Blobs are fetched lazily (design 4.5): only for a winner that must be
//! written, and before first contact never while a discover cycle runs,
//! since the cycle may supersede it; after first contact nothing in discover
//! holds them (M7.6 B12). Small blobs download in batches
//! (see `fetch`). A download
//! that does not match its digest is deleted and tried again after the
//! transfer backoff. A blob the remote lacks, or one spoiled three times in a
//! row, is parked: its paths get a `missing_object` row and wait for the next
//! discover cycle, while the other plans proceed.
//!
//! A path that cannot be installed (a directory, link or special file in the
//! way, a name that differs from another only by case, a filesystem without
//! atomic exchange, an install that fails) becomes a `pending` row; its
//! target stays dirty and is tried again within the step budget, without
//! holding back the other paths.
//!
//! A step's cost follows what can move (M2 review): resolve sees only the
//! files marked dirty since it last looked, and a step looks again only at
//! plans whose download arrived, plans that fit a free download slot, and at
//! most [`BUDGET`] others (see `queue`).
//!
//! Documents (M3.2) are not installed: each one whose desired cells differ
//! from its cells on disk is written through its adapter (see `document`).

mod cases;
mod check;
mod document;
mod exchange;
mod fetch;
mod install;
mod queue;
mod recover;
mod settle;

use std::collections::BTreeMap;

use crate::capture::holding;
use crate::engine::Ctx;
use crate::ledger::PendingKind;
use crate::model::{Digest, RelPath, Value};
use crate::resolve::Plan;
use crate::staging;
use crate::testing::Crashed;
use check::{Check, check, staged};
use document::Documents;
use fetch::Fetcher;
use install::{Install, Outcome};
use queue::{Queue, State, resolved};

pub(crate) use fetch::clear_batch;
pub(crate) use recover::{recover, sweep};

/// The kinds of `pending` row a successful install clears.
const INSTALL_KINDS: [PendingKind; 6] = [
    PendingKind::Unreadable,
    PendingKind::MissingObject,
    PendingKind::Changing,
    PendingKind::Unsupported,
    PendingKind::NoExchange,
    PendingKind::Protected,
];

/// Plans a step checks beyond those whose download arrived or that fit a
/// free download slot: new, hinted and blocked ones, round-robin.
const BUDGET: usize = 1_000;

/// The materialize pump: its plans and its downloads.
#[derive(Default)]
pub(crate) struct Materializer {
    queue: Queue,
    fetch: Fetcher,
    docs: Documents,
    /// Plans of the last pump left waiting: their download could not start
    /// (its slot was busy, the blob waits after a failed download, or, before
    /// first contact, a discover cycle or catch-up runs), or the budget ran
    /// out before they were checked.
    waiting: usize,
}

/// What one pump call did.
#[derive(Default)]
pub(crate) struct Applied {
    /// Paths installed or removed.
    pub applied: Vec<RelPath>,
    /// Paths that changed since capture last saw them: capture them first.
    pub hints: Vec<RelPath>,
}

/// What one pump shares while it looks at its plans.
struct Pass {
    now: i64,
    /// The delete guard holds deletions (see `check`).
    held: bool,
    /// Downloads may start.
    fetch: bool,
    names: cases::Listings,
    needs: BTreeMap<Digest, usize>,
    /// The plans to install, as one group, once every plan was looked at.
    installs: Vec<Install>,
    done: Applied,
}

impl Materializer {
    /// No download runs, no plan waits for one, and no document waits for
    /// its store.
    pub fn idle(&self) -> bool {
        self.fetch.idle() && self.waiting == 0 && self.docs.waiting() == 0
    }

    /// A discover cycle a poll or a request started: parked blobs and
    /// blocked plans are tried again. A cycle that only applies a
    /// catch-up's next slice does not call it (M7.6 B9).
    pub fn unpark(&mut self) {
        self.fetch.unpark();
        self.queue.recheck_blocked();
    }

    /// Resolves the files marked dirty since the last call, and queues the
    /// documents with a target marked since then.
    pub fn refresh(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        let docs = self.queue.refresh(ctx)?;
        self.docs.add(docs);
        Ok(())
    }

    /// Harvests finished downloads, and when `install` is set installs every
    /// plan it looks at whose blob is staged and whose path still matches the
    /// index. Downloads start only when `fetch` is set.
    pub fn pump(
        &mut self,
        ctx: &mut Ctx<'_>,
        install: bool,
        fetch: bool,
    ) -> anyhow::Result<Applied> {
        let arrived = self.fetch.harvest(ctx)?;
        self.queue
            .harvested(&arrived, |digest| self.fetch.carries(digest));
        self.waiting = 0;
        if !install {
            return Ok(Applied::default());
        }
        let mut pass = Pass {
            now: ctx.clock.now_ms(),
            held: holding(ctx.ledger)?,
            fetch,
            names: cases::Listings::default(),
            needs: self.queue.needs(),
            installs: Vec::new(),
            done: Applied::default(),
        };
        for digest in &arrived {
            if !pass.needs.contains_key(digest) {
                staging::unstage(ctx.ledger, ctx.paths, *digest)?;
            }
        }
        let mut budget = BUDGET;
        let mut resume = None;
        for path in self.queue.round() {
            let look = match self.queue.state(&path) {
                None | Some(State::InFlight(_)) => false,
                Some(State::Ready) => true,
                Some(State::Fetch(digest, len)) => {
                    let can = fetch && self.fetch.can_take(ctx, &digest, len);
                    self.waiting += usize::from(!can);
                    can
                }
                Some(state @ (State::Check | State::Blocked)) => {
                    if budget > 0 {
                        budget -= 1;
                        true
                    } else {
                        resume.get_or_insert_with(|| path.clone());
                        self.waiting += usize::from(state == State::Check);
                        false
                    }
                }
            };
            if look {
                self.look(ctx, &path, &mut pass)?;
            }
        }
        self.queue.resume_at(resume);
        self.install(ctx, &mut pass)?;
        self.docs.pump(ctx, &mut pass.done)?;
        self.fetch.start(ctx)?;
        self.queue
            .harvested(&[], |digest| self.fetch.carries(digest));
        Ok(pass.done)
    }

    /// Resolves one plan afresh, revalidates its path, then fetches its blob
    /// or installs it.
    fn look(&mut self, ctx: &mut Ctx<'_>, path: &RelPath, pass: &mut Pass) -> anyhow::Result<()> {
        let Some(plan) = resolved(ctx, path)? else {
            self.queue.remove(path);
            return Ok(());
        };
        if install::protected(ctx, &plan.path, pass.now)? {
            ctx.ledger.set_pending(
                plan.path.as_str(),
                PendingKind::Protected,
                "an editor has this file open",
                pass.now,
            )?;
            self.queue.set(plan, State::Blocked);
            return Ok(());
        }
        let present = match check(ctx, &plan, pass.held, &mut pass.names)? {
            Check::Install { present } => present,
            Check::Hint => {
                pass.done.hints.push(plan.path.clone());
                self.queue.set(plan, State::Check);
                return Ok(());
            }
            Check::Wait => {
                self.queue.set(plan, State::Blocked);
                return Ok(());
            }
            Check::Problem { path, kind, detail } => {
                ctx.ledger.set_pending(&path, kind, &detail, pass.now)?;
                self.queue.set(plan, State::Blocked);
                return Ok(());
            }
        };
        if let Value::Blob { sha256, len } = plan.winner.value {
            if !staged(ctx, &sha256)? {
                self.fetch_for(ctx, plan, sha256, len, pass)?;
                return Ok(());
            }
        }
        // Another name equal under case to this one is refused this pump.
        pass.names.added(&ctx.paths.root, &plan.path);
        pass.installs.push(Install { plan, present });
        Ok(())
    }

    /// Queues the plan's blob for download, or says why it cannot be.
    fn fetch_for(
        &mut self,
        ctx: &mut Ctx<'_>,
        plan: Plan,
        sha256: Digest,
        len: u64,
        pass: &Pass,
    ) -> anyhow::Result<()> {
        if let Some(why) = self.fetch.parked(&sha256) {
            ctx.ledger.set_pending(
                plan.path.as_str(),
                PendingKind::MissingObject,
                why,
                pass.now,
            )?;
            self.queue.set(plan, State::Blocked);
        } else if pass.fetch && self.fetch.take(ctx, sha256, len, &plan.path) {
            self.queue.set(plan, State::InFlight(sha256));
        } else {
            self.waiting += 1;
            self.queue.set(plan, State::Fetch(sha256, len));
        }
        Ok(())
    }

    /// Installs the pump's group and records how each install went.
    fn install(&mut self, ctx: &mut Ctx<'_>, pass: &mut Pass) -> anyhow::Result<()> {
        let group = std::mem::take(&mut pass.installs);
        let outcomes = install::install(ctx, &group)?;
        for (Install { plan, .. }, outcome) in group.into_iter().zip(outcomes) {
            self.installed(ctx, plan, outcome, pass)?;
        }
        Ok(())
    }

    fn installed(
        &mut self,
        ctx: &mut Ctx<'_>,
        plan: Plan,
        outcome: anyhow::Result<Outcome>,
        pass: &mut Pass,
    ) -> anyhow::Result<()> {
        match outcome {
            Ok(Outcome::Applied) => {
                ctx.ledger
                    .clear_pending(plan.path.as_str(), &INSTALL_KINDS)?;
                release(ctx, &plan.winner.value, &mut pass.needs)?;
                pass.done.applied.push(plan.path.clone());
                self.queue.remove(&plan.path);
            }
            Ok(Outcome::Hint) => {
                pass.done.hints.push(plan.path.clone());
                self.queue.set(plan, State::Check);
            }
            Ok(Outcome::Deferred) => self.queue.set(plan, State::Blocked),
            Err(error) if error.is::<Crashed>() => return Err(error),
            Err(error) => {
                ctx.ledger.set_pending(
                    plan.path.as_str(),
                    PendingKind::Unreadable,
                    &format!("{error:#}"),
                    pass.now,
                )?;
                self.queue.set(plan, State::Blocked);
            }
        }
        Ok(())
    }
}

/// An installed blob's staged copy is dropped once no other queued plan
/// writes it and the remote holds it, so it can be fetched again.
fn release(
    ctx: &mut Ctx<'_>,
    value: &Value,
    needs: &mut BTreeMap<Digest, usize>,
) -> anyhow::Result<()> {
    let Value::Blob { sha256, .. } = value else {
        return Ok(());
    };
    let left = needs.get_mut(sha256).map_or(0, |left| {
        *left = left.saturating_sub(1);
        *left
    });
    if left == 0 && ctx.ledger.blob(*sha256)?.is_some_and(|blob| blob.remote) {
        staging::unstage(ctx.ledger, ctx.paths, *sha256)?;
    }
    Ok(())
}
