//! Conflicts (plan unit M3.1, contract 5.3, design D2 and 4.2).
//!
//! A target is in conflict while its candidates hold two or more distinct
//! values. The newest wins on every replica; the others are losers, kept and
//! restorable. Restoring a loser or dismissing the conflict records a local
//! revision whose mutation observes every candidate, so it closes the
//! conflict on every replica once published. Materialize then writes its
//! value like any other winner, fetching the blob when it is not staged.
//!
//! Document cells follow the row rule (M3.2, milestone review of M3): a
//! row's conflict has what the row rule shows as its winner, and a field of
//! a row the rule hides is in no listed conflict, since choosing a value
//! for it would bring the row back. A row is in conflict when
//!
//! - its `Row` candidates differ and its winner is `Present`;
//! - its winner is `Deleted` but a newer field edit keeps it visible: the
//!   winner is that edit, as `Present`, and every deletion is a loser, as a
//!   file's deletion that lost to a newer edit is;
//! - its winner is `Deleted`, it is hidden, and it deleted field edits it
//!   never observed: each such edit's revision is a loser, as `Present`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use anyhow::{Context, bail};

use crate::ledger::Ledger;
use crate::model::{Mutation, RelPath, RevisionId, Target, Value, seal};
use crate::register::{Candidate, clamp_at, conflicted, winner};
use crate::table::{RowFields, fields_by_row, row_visible};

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
    let losers = candidates
        .iter()
        .filter(|candidate| candidate.value != best.value)
        .cloned()
        .collect();
    Some(made(target, best, losers))
}

fn made(target: &Target, winner: Candidate, mut losers: Vec<Candidate>) -> Conflict {
    losers.sort_by_key(|loser| std::cmp::Reverse((loser.at, loser.replica, loser.rev)));
    Conflict {
        target: target.clone(),
        winner,
        losers,
    }
}

/// Every open conflict, sorted by target. A document's targets are looked
/// at together, once, when one of them is conflicted or it has a deleted
/// row.
pub(crate) fn list(ledger: &Ledger) -> anyhow::Result<Vec<Conflict>> {
    let mut out = BTreeMap::new();
    let mut docs: BTreeSet<RelPath> = ledger.docs_with_deleted_rows()?.into_iter().collect();
    for target in ledger.conflicted_targets()? {
        if let Some(doc) = target.doc() {
            docs.insert(doc.clone());
        } else if let Some(found) = conflict(&target, &ledger.candidates(&target)?) {
            out.insert(target, found);
        }
    }
    for doc in &docs {
        for found in doc_conflicts(ledger, doc, None)? {
            out.insert(found.target.clone(), found);
        }
    }
    Ok(out.into_values().collect())
}

/// The conflicts of the document `doc`, or of its one target `only`.
fn doc_conflicts(
    ledger: &Ledger,
    doc: &RelPath,
    only: Option<&Target>,
) -> anyhow::Result<Vec<Conflict>> {
    let all = ledger.doc_candidates(doc)?;
    let rows = fields_by_row(&all);
    let mut out = Vec::new();
    for (target, held) in &all {
        if only.is_some_and(|only| only != target) {
            continue;
        }
        let found = match target {
            Target::Row { table, row } => {
                row_conflict(ledger, target, held, rows.get(&(table, row.as_str())))?
            }
            Target::Field { table, row, .. } => conflict(target, held).filter(|_| {
                let row_target = Target::Row {
                    table: table.clone(),
                    row: row.clone(),
                };
                all.get(&row_target)
                    .is_some_and(|row_held| row_visible(row_held, rows.get(&(table, row.as_str()))))
            }),
            Target::Meta { .. } | Target::File(_) => conflict(target, held),
        };
        out.extend(found);
    }
    Ok(out)
}

/// The conflict of one `Row` target by the row rule (see the module).
fn row_conflict(
    ledger: &Ledger,
    target: &Target,
    held: &[Candidate],
    fields: Option<&RowFields<'_>>,
) -> anyhow::Result<Option<Conflict>> {
    let Some(best) = winner(held).filter(|best| best.value == Value::Deleted) else {
        return Ok(conflict(target, held));
    };
    let deletions = || {
        held.iter()
            .filter(|candidate| candidate.value == Value::Deleted)
            .cloned()
            .collect()
    };
    if let Some(keeper) = fields
        .and_then(|fields| fields.newest)
        .filter(|newest| newest.at > best.at)
    {
        let shown = Candidate {
            value: Value::Present,
            ..keeper.clone()
        };
        return Ok(Some(made(target, shown, deletions())));
    }
    let mut losers: Vec<Candidate> = held
        .iter()
        .filter(|candidate| candidate.value != Value::Deleted)
        .cloned()
        .collect();
    let unseen: Vec<&Candidate> = fields
        .map(|fields| fields.winners.iter().map(|(_, edit)| *edit))
        .into_iter()
        .flatten()
        .filter(|edit| matches!(edit.value, Value::Text(_)) && edit.at <= best.at)
        .collect();
    if !unseen.is_empty() {
        let observed = ledger.observed_set(target)?;
        for edit in unseen {
            let listed = losers.iter().any(|loser| loser.rev == edit.rev);
            if !listed && !observed.contains(&edit.rev) {
                losers.push(Candidate {
                    value: Value::Present,
                    ..edit.clone()
                });
            }
        }
    }
    Ok((!losers.is_empty()).then(|| made(target, best.clone(), losers)))
}

/// The open conflict on `target` as [`list`] shows it, and for a `Row`
/// every candidate of its fields.
fn conflict_of(
    ledger: &Ledger,
    target: &Target,
) -> anyhow::Result<(Option<Conflict>, Vec<Candidate>)> {
    let Some(doc) = target.doc() else {
        return Ok((conflict(target, &ledger.candidates(target)?), Vec::new()));
    };
    let found = doc_conflicts(ledger, doc, Some(target))?.pop();
    let fields = match target {
        Target::Row { table, row } => {
            let all = ledger.doc_candidates(doc)?;
            fields_by_row(&all)
                .get(&(table, row.as_str()))
                .map(|fields| {
                    fields
                        .all
                        .iter()
                        .map(|&candidate| candidate.clone())
                        .collect()
                })
                .unwrap_or_default()
        }
        _ => Vec::new(),
    };
    Ok((found, fields))
}

/// What a choice was made against: the conflict as its reviewer saw it
/// (M5 review, M7.6). A part left `None` is not checked; the default checks
/// nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The listed winner.
    pub winner: Option<RevisionId>,
    /// Every listed loser.
    pub losers: Option<Vec<RevisionId>>,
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
            } => {
                let ids = |revs: &[RevisionId]| {
                    revs.iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let mut what = Vec::new();
                if !added.is_empty() {
                    what.push(format!("new: {}", ids(added)));
                }
                if !gone.is_empty() {
                    what.push(format!("gone: {}", ids(gone)));
                }
                write!(
                    f,
                    "the other versions of {} changed since it was reviewed ({}); review it again",
                    target.key(),
                    what.join("; ")
                )
            }
        }
    }
}

impl std::error::Error for ConflictChanged {}

/// The refusal a choice made against `seen` meets when [`list`] shows
/// `found` on `target` now, or `None` when `seen` still holds.
fn changed(target: &Target, found: Option<&Conflict>, seen: &Seen) -> Option<ConflictChanged> {
    if seen.winner.is_none() && seen.losers.is_none() {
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
    let was: BTreeSet<RevisionId> = seen.losers.iter().flatten().copied().collect();
    let now: BTreeSet<RevisionId> = found.losers.iter().map(|loser| loser.rev).collect();
    if seen.losers.is_none() || was == now {
        return None;
    }
    Some(ConflictChanged::Losers {
        target: target.clone(),
        added: now.difference(&was).copied().collect(),
        gone: was.difference(&now).copied().collect(),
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
            refused.contains(&format!("new: {}", rev(3)))
                && refused.contains("changed since it was reviewed"),
            "{refused}"
        );
        assert_eq!(
            changed(&target, None, &seen(Some(vec![rev(1)]))),
            Some(ConflictChanged::Closed { target })
        );
    }
}
