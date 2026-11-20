//! Conflicts (plan unit M3.1, contract 5.3, design D2 and 4.2).
//!
//! A target is in conflict while its candidates hold two or more distinct
//! values. The newest wins on every replica; the others are losers, kept and
//! restorable. Restoring a loser or dismissing the conflict records a local
//! revision whose mutation observes every candidate, so it closes the
//! conflict on every replica once published. Materialize then writes its
//! value like any other winner, fetching the blob when it is not staged.

use anyhow::{Context, bail};

use crate::ledger::Ledger;
use crate::model::{Mutation, RevisionId, Target, seal};
use crate::register::{Candidate, clamp_at, conflicted, winner};

/// A target whose candidates hold two or more distinct values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub target: Target,
    pub winner: Candidate,
    /// Every candidate whose value differs from the winner's, newest
    /// `(at, replica, rev)` first.
    pub losers: Vec<Candidate>,
}

/// The conflict `candidates` make on `target`, if they make one.
#[must_use]
pub fn conflict(target: &Target, candidates: &[Candidate]) -> Option<Conflict> {
    if !conflicted(candidates) {
        return None;
    }
    let best = winner(candidates)?.clone();
    let mut losers: Vec<Candidate> = candidates
        .iter()
        .filter(|candidate| candidate.value != best.value)
        .cloned()
        .collect();
    losers.sort_by_key(|loser| std::cmp::Reverse((loser.at, loser.replica, loser.rev)));
    Some(Conflict {
        target: target.clone(),
        winner: best,
        losers,
    })
}

/// Every open conflict, sorted by target.
pub(crate) fn list(ledger: &Ledger) -> anyhow::Result<Vec<Conflict>> {
    let mut out = Vec::new();
    for target in ledger.conflicted_targets()? {
        if let Some(found) = conflict(&target, &ledger.candidates(&target)?) {
            out.push(found);
        }
    }
    Ok(out)
}

/// Records a local revision that gives `target` the value of the candidate
/// `chosen` (the winner when `None`) and observes every candidate. Refuses a
/// `chosen` that is not a current candidate. Records nothing when the
/// target is not in conflict.
pub(crate) fn choose(
    ledger: &mut Ledger,
    actor: &str,
    now_ms: i64,
    target: &Target,
    chosen: Option<&RevisionId>,
) -> anyhow::Result<()> {
    let candidates = ledger.candidates(target)?;
    let pick = match chosen {
        Some(rev) => candidates
            .iter()
            .find(|candidate| candidate.rev == *rev)
            .with_context(|| format!("revision {rev} is not a candidate of {}", target.key()))?,
        None => winner(&candidates)
            .with_context(|| format!("{} has no candidates", target.key()))?,
    };
    if !conflicted(&candidates) {
        return Ok(());
    }
    let Some(newest) = candidates.iter().map(|candidate| candidate.at).max() else {
        bail!("{} has no candidates", target.key());
    };
    let mutation = Mutation {
        target: target.clone(),
        value: pick.value.clone(),
        observed: candidates.iter().map(|candidate| candidate.rev).collect(),
        at: clamp_at(now_ms, Some(newest), now_ms),
        mtime_ms: ledger.mutation_mtime(target, pick.rev)?,
        ext: std::collections::BTreeMap::new(),
    };
    let revision = seal(ledger.replica(), actor, now_ms, vec![mutation])?;
    ledger.record_choice(&revision)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Digest, Value};
    use crate::testing::{file, replica};

    fn candidate(rev: u8, replica_n: u8, at: i64, value: &str) -> Candidate {
        Candidate {
            rev: RevisionId(Digest([rev; 32])),
            replica: replica(replica_n),
            at,
            value: Value::Text(value.to_owned()),
        }
    }

    #[test]
    fn equal_values_make_no_conflict() {
        let same = [candidate(1, 1, 10, "x"), candidate(2, 2, 20, "x")];
        assert_eq!(conflict(&file("a.md"), &same), None);
        assert_eq!(conflict(&file("a.md"), &[]), None);
    }

    #[test]
    fn losers_differ_from_the_winner_and_come_newest_first() {
        let all = [
            candidate(1, 1, 10, "old"),
            candidate(2, 2, 30, "new"),
            candidate(3, 3, 20, "mid"),
            candidate(4, 4, 5, "new"),
        ];
        let found = conflict(&file("a.md"), &all).expect("a conflict");
        assert_eq!(found.winner, all[1]);
        assert_eq!(found.losers, [all[2].clone(), all[0].clone()]);
    }
}
