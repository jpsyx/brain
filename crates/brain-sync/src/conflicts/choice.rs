//! The owner's choices on an open conflict (plan unit M3.1, M5 review,
//! M7.6): what a choice was made against, why it is refused, and the
//! revision it records.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use anyhow::{Context, bail};

use super::{Conflict, conflict_of, revisions};
use crate::ledger::Ledger;
use crate::model::{Mutation, RevisionId, Target, seal};
use crate::register::{Candidate, clamp_at, winner};

/// What a choice was made against: the conflict as its reviewer saw it
/// (M5 review, M7.6). A part left `None` is not checked; the default checks
/// nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The listed winner.
    pub winner: Option<RevisionId>,
    /// Every listed loser.
    pub losers: Option<Vec<RevisionId>>,
    /// For a `Row`, its listed [`Conflict::field_candidates`].
    pub field_candidates: Option<Vec<RevisionId>>,
}

/// Why a choice made against a [`Seen`] conflict was refused. Nothing was
/// recorded; the caller lists the conflicts and decides again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictChanged {
    /// The target is no longer in conflict.
    Closed { target: Target },
    /// Another version became current.
    Winner {
        target: Target,
        seen: RevisionId,
        now: RevisionId,
    },
    /// The other versions are not the ones reviewed: `added` arrived since
    /// and `gone` left.
    Losers {
        target: Target,
        added: Vec<RevisionId>,
        gone: Vec<RevisionId>,
    },
    /// The candidates of a row's fields are not the ones reviewed: `added`
    /// arrived since and `gone` left.
    Fields {
        target: Target,
        added: Vec<RevisionId>,
        gone: Vec<RevisionId>,
    },
}

impl fmt::Display for ConflictChanged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed { target } => write!(
                f,
                "{} is no longer in conflict; list the conflicts again",
                target.key()
            ),
            Self::Winner { target, seen, now } => write!(
                f,
                "the current version of {} changed since it was reviewed (it was revision {seen}, it is now {now}); review it again",
                target.key()
            ),
            Self::Losers {
                target,
                added,
                gone,
            } => write!(
                f,
                "the other versions of {} changed since it was reviewed ({}); review it again",
                target.key(),
                difference_text(added, gone)
            ),
            Self::Fields {
                target,
                added,
                gone,
            } => write!(
                f,
                "the field versions of row {} changed since it was reviewed ({}); review it again",
                target.key(),
                difference_text(added, gone)
            ),
        }
    }
}

/// `not reviewed: <ids>; no longer listed: <ids>`, each part only when it
/// names something.
fn difference_text(added: &[RevisionId], gone: &[RevisionId]) -> String {
    let ids = |revs: &[RevisionId]| {
        revs.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut parts = Vec::new();
    if !added.is_empty() {
        parts.push(format!("not reviewed: {}", ids(added)));
    }
    if !gone.is_empty() {
        parts.push(format!("no longer listed: {}", ids(gone)));
    }
    parts.join("; ")
}

impl std::error::Error for ConflictChanged {}

/// The refusal a choice made against `seen` meets when [`list`](super::list) shows
/// `found` on `target` now, or `None` when `seen` still holds.
fn changed(target: &Target, found: Option<&Conflict>, seen: &Seen) -> Option<ConflictChanged> {
    if *seen == Seen::default() {
        return None;
    }
    let Some(found) = found else {
        return Some(ConflictChanged::Closed {
            target: target.clone(),
        });
    };
    if let Some(winner) = seen.winner.filter(|winner| *winner != found.winner.rev) {
        return Some(ConflictChanged::Winner {
            target: target.clone(),
            seen: winner,
            now: found.winner.rev,
        });
    }
    let losers = revisions(&found.losers);
    if let Some((added, gone)) = seen
        .losers
        .as_deref()
        .and_then(|was| difference(was, &losers))
    {
        return Some(ConflictChanged::Losers {
            target: target.clone(),
            added,
            gone,
        });
    }
    let (added, gone) = seen
        .field_candidates
        .as_deref()
        .and_then(|was| difference(was, &found.field_candidates))?;
    Some(ConflictChanged::Fields {
        target: target.clone(),
        added,
        gone,
    })
}

/// What `now` has that `was` lacks, and what `was` has that `now` lacks;
/// `None` when they are the same set.
fn difference(
    was: &[RevisionId],
    now: &[RevisionId],
) -> Option<(Vec<RevisionId>, Vec<RevisionId>)> {
    let was: BTreeSet<RevisionId> = was.iter().copied().collect();
    let now: BTreeSet<RevisionId> = now.iter().copied().collect();
    (was != now).then(|| {
        (
            now.difference(&was).copied().collect(),
            was.difference(&now).copied().collect(),
        )
    })
}

/// Records a local revision that gives `target` the value of the candidate
/// `chosen` (the listed winner when `None`) and observes every candidate,
/// every listed loser, and for a row every candidate of its fields, so a
/// restored deletion is later than every edit of the row. Refuses a
/// `chosen` that is neither a current candidate nor in the listed
/// conflict. Records nothing when [`list`] shows no conflict on the target,
/// as for a field of a row the row rule hides.
///
/// `seen` is the conflict the choice was made against (M5 review, M7.6).
/// The choice is refused with [`ConflictChanged`] when the conflict closed,
/// another version became current, or the other versions are not the ones
/// seen, so a choice never acts on a state nobody reviewed.
pub(crate) fn choose(
    ledger: &mut Ledger,
    actor: &str,
    now_ms: i64,
    target: &Target,
    chosen: Option<&RevisionId>,
    seen: &Seen,
) -> anyhow::Result<()> {
    let candidates = ledger.candidates(target)?;
    let (found, fields) = conflict_of(ledger, target)?;
    if let Some(refused) = changed(target, found.as_ref(), seen) {
        return Err(refused.into());
    }
    let listed: Vec<&Candidate> = found
        .iter()
        .flat_map(|found| std::iter::once(&found.winner).chain(&found.losers))
        .collect();
    let pick = match chosen {
        Some(rev) => candidates
            .iter()
            .chain(listed.iter().copied())
            .find(|candidate| candidate.rev == *rev)
            .with_context(|| format!("revision {rev} is not a candidate of {}", target.key()))?,
        None => listed
            .first()
            .copied()
            .or_else(|| winner(&candidates))
            .with_context(|| format!("{} has no candidates", target.key()))?,
    };
    if found.is_none() {
        return Ok(());
    }
    let seen: Vec<&Candidate> = candidates
        .iter()
        .chain(listed.iter().copied())
        .chain(&fields)
        .collect();
    let Some(newest) = seen.iter().map(|candidate| candidate.at).max() else {
        bail!("{} has no candidates", target.key());
    };
    let mutation = Mutation {
        target: target.clone(),
        value: pick.value.clone(),
        observed: seen.iter().map(|candidate| candidate.rev).collect(),
        at: clamp_at(now_ms, Some(newest), now_ms),
        mtime_ms: ledger.mutation_mtime(target, pick.rev)?,
        ext: BTreeMap::new(),
    };
    let revision = seal(ledger.replica(), actor, now_ms, vec![mutation])?;
    ledger.record_choice(&revision)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conflicts::conflict;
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
    fn a_choice_is_refused_unless_the_versions_seen_are_the_versions_listed() {
        let target = file("a.md");
        let all = [
            candidate(1, 1, 10, "old"),
            candidate(2, 2, 30, "new"),
            candidate(3, 3, 20, "mid"),
        ];
        let found = conflict(&target, &all).expect("a conflict");
        let rev = |n: u8| RevisionId(Digest([n; 32]));
        let seen = |losers: Option<Vec<RevisionId>>| Seen {
            winner: Some(rev(2)),
            losers,
            field_candidates: None,
        };

        assert_eq!(changed(&target, None, &Seen::default()), None);
        assert_eq!(changed(&target, Some(&found), &seen(None)), None);
        assert_eq!(
            changed(&target, Some(&found), &seen(Some(vec![rev(1), rev(3)]))),
            None,
            "the order of the losers does not matter"
        );
        assert_eq!(
            changed(&target, Some(&found), &seen(Some(vec![rev(1), rev(4)]))),
            Some(ConflictChanged::Losers {
                target: target.clone(),
                added: vec![rev(3)],
                gone: vec![rev(4)],
            })
        );
        let refused = changed(&target, Some(&found), &seen(Some(vec![rev(1)])))
            .expect("a new loser")
            .to_string();
        assert!(
            refused.contains(&format!("not reviewed: {}", rev(3)))
                && refused.contains("changed since it was reviewed"),
            "{refused}"
        );
        assert_eq!(
            changed(&target, None, &seen(Some(vec![rev(1)]))),
            Some(ConflictChanged::Closed {
                target: target.clone()
            })
        );

        let row = Conflict {
            field_candidates: vec![rev(5), rev(6)],
            ..found
        };
        let fields = |field_candidates: Vec<RevisionId>| Seen {
            field_candidates: Some(field_candidates),
            ..seen(Some(vec![rev(1), rev(3)]))
        };
        assert_eq!(
            changed(&target, Some(&row), &fields(vec![rev(6), rev(5)])),
            None
        );
        assert_eq!(
            changed(&target, Some(&row), &fields(vec![rev(5)])),
            Some(ConflictChanged::Fields {
                target,
                added: vec![rev(6)],
                gone: Vec::new(),
            })
        );
    }
}
