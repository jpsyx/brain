//! Open conflicts and the owner's choices on them (plan unit M3.4, M5
//! review): restore a losing candidate, or dismiss in favor of the winner.

use super::Engine;
use crate::conflicts::{self, Conflict, Seen};
use crate::model::{RevisionId, Target};

impl Engine {
    /// Every open conflict: each target whose candidates hold two or more
    /// distinct values, sorted by target.
    pub fn conflicts(&self) -> anyhow::Result<Vec<Conflict>> {
        conflicts::list(&self.ledger)
    }

    /// Makes the candidate `loser` of `target` current again: records a
    /// local revision with its value that observes every candidate. Refuses
    /// a revision that is not a current candidate.
    pub fn restore(&mut self, target: &Target, loser: &RevisionId) -> anyhow::Result<()> {
        self.restore_seen(target, loser, &Seen::default())
    }

    /// Keeps the winner of `target`: records a local revision with its value
    /// that observes every candidate.
    pub fn dismiss(&mut self, target: &Target) -> anyhow::Result<()> {
        self.dismiss_seen(target, &Seen::default())
    }

    /// [`Self::restore`] made against the conflict `seen` (M5 review, M7.6):
    /// refused with a [`conflicts::ConflictChanged`], recording nothing, when
    /// the conflict closed, its winner changed, or its losers are not the
    /// ones seen.
    pub fn restore_seen(
        &mut self,
        target: &Target,
        loser: &RevisionId,
        seen: &Seen,
    ) -> anyhow::Result<()> {
        let now = self.clock.now_ms();
        conflicts::choose(
            &mut self.ledger,
            &self.actor,
            now,
            target,
            Some(loser),
            seen,
        )
    }

    /// [`Self::dismiss`] made against the conflict `seen`, refused like
    /// [`Self::restore_seen`].
    pub fn dismiss_seen(&mut self, target: &Target, seen: &Seen) -> anyhow::Result<()> {
        let now = self.clock.now_ms();
        conflicts::choose(&mut self.ledger, &self.actor, now, target, None, seen)
    }
}
