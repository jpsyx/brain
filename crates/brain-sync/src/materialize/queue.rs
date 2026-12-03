//! The plans materialize works on (M2 review). Resolve looks only at the
//! dirty files marked since it last looked, so a step costs what changed,
//! not the size of the dirty set. Each plan carries where it stands, so a
//! step looks again only at plans that can move: a download arrived, a slot
//! has room, or a plan is new, hinted or blocked (those within a budget,
//! round-robin).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;

use crate::engine::Ctx;
use crate::model::{Digest, RelPath, Target, Value};
use crate::resolve::{self, Plan};

/// Where one plan stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    /// To be revalidated: new, changed, or hinted back to capture.
    Check,
    /// Needs this blob downloaded, and no download carries it yet.
    Fetch(Digest, u64),
    /// A running download carries its blob.
    InFlight(Digest),
    /// Its blob arrived: install it.
    Ready,
    /// A `pending` row says why it cannot be installed; tried again within
    /// the budget, never waited for.
    Blocked,
}

/// The dirty files with a winner to install.
#[derive(Default)]
pub(super) struct Queue {
    plans: BTreeMap<RelPath, (Plan, State)>,
    /// The newest dirty mark resolved. `None` before the first refresh.
    mark: Option<i64>,
    /// Where the next round of budgeted checks starts.
    cursor: Option<RelPath>,
}

impl Queue {
    /// Resolves the dirty files marked since the last refresh: each becomes
    /// a plan to check, or leaves the queue when it needs no install.
    /// Returns the documents with a target marked since then.
    pub fn refresh(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<BTreeSet<RelPath>> {
        let (targets, newest) = ctx.ledger.dirty_since(self.mark.unwrap_or(-1))?;
        self.mark = Some(newest);
        let mut docs = BTreeSet::new();
        for target in targets {
            let Target::File(path) = target else {
                docs.extend(target.doc().cloned());
                continue;
            };
            match resolved(ctx, &path)? {
                Some(plan) => {
                    self.plans.insert(path, (plan, State::Check));
                }
                None => {
                    self.plans.remove(&path);
                }
            }
        }
        Ok(docs)
    }

    pub fn set(&mut self, plan: Plan, state: State) {
        self.plans.insert(plan.path.clone(), (plan, state));
    }

    pub fn remove(&mut self, path: &RelPath) {
        self.plans.remove(path);
    }

    pub fn state(&self, path: &RelPath) -> Option<State> {
        self.plans.get(path).map(|(_, state)| *state)
    }

    /// Every queued path, starting at the cursor and wrapping round.
    pub fn round(&self) -> Vec<RelPath> {
        let start = self.cursor.as_ref();
        let (after, before): (Vec<&RelPath>, Vec<&RelPath>) = self
            .plans
            .keys()
            .partition(|path| start.is_none_or(|start| *path >= start));
        after.into_iter().chain(before).cloned().collect()
    }

    /// The next round starts at `path`, or at the first path.
    pub fn resume_at(&mut self, path: Option<RelPath>) {
        self.cursor = path;
    }

    /// After the downloads were harvested: plans whose blob arrived are
    /// ready, and plans whose download ended without it are checked again.
    pub fn harvested(&mut self, arrived: &[Digest], carried: impl Fn(&Digest) -> bool) {
        for (_, state) in self.plans.values_mut() {
            match *state {
                State::InFlight(digest) | State::Fetch(digest, _) if arrived.contains(&digest) => {
                    *state = State::Ready;
                }
                State::InFlight(digest) if !carried(&digest) => *state = State::Check,
                _ => {}
            }
        }
    }

    /// A discover cycle a poll or a request started: blocked plans are
    /// checked again. A cycle that only applies a catch-up's next slice does
    /// not call it (M7.6 B9).
    pub fn recheck_blocked(&mut self) {
        for (_, state) in self.plans.values_mut() {
            if *state == State::Blocked {
                *state = State::Check;
            }
        }
    }

    /// How many queued plans write each blob.
    pub fn needs(&self) -> BTreeMap<Digest, usize> {
        let mut out = BTreeMap::new();
        for (plan, _) in self.plans.values() {
            if let Value::Blob { sha256, .. } = plan.winner.value {
                *out.entry(sha256).or_default() += 1;
            }
        }
        out
    }
}

/// Resolves one file afresh, counted for the tests.
pub(super) fn resolved(ctx: &mut Ctx<'_>, path: &RelPath) -> anyhow::Result<Option<Plan>> {
    if let Some(count) = &ctx.hooks.targets_resolved {
        count.fetch_add(1, Ordering::SeqCst);
    }
    resolve::one(ctx.ledger, &ctx.paths.root, ctx.policy, path)
}
