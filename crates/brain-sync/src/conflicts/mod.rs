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

mod choice;

use std::collections::{BTreeMap, BTreeSet};

use crate::ledger::Ledger;
use crate::model::{RelPath, RevisionId, Target, Value};
use crate::register::{Candidate, conflicted, winner};
use crate::table::{RowFields, fields_by_row, row_visible};

pub(crate) use choice::choose;
pub use choice::{ConflictChanged, Seen};

/// A target whose candidates hold two or more distinct values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub target: Target,
    pub winner: Candidate,
    /// Every candidate whose value differs from the winner's, newest
    /// `(at, replica, rev)` first.
    pub losers: Vec<Candidate>,
    /// For a `Row`, the revision of every candidate of the row's fields,
    /// sorted: a choice on the row observes them all (M7.6 review). Empty
    /// for any other target.
    pub field_candidates: Vec<RevisionId>,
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
        field_candidates: Vec::new(),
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
                let fields = rows.get(&(table, row.as_str()));
                row_conflict(ledger, target, held, fields)?.map(|mut found| {
                    found.field_candidates = revisions(
                        fields
                            .into_iter()
                            .flat_map(|fields| fields.all.iter().copied()),
                    );
                    found
                })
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

/// The revisions of `candidates`, sorted, each once.
fn revisions<'a>(candidates: impl IntoIterator<Item = &'a Candidate>) -> Vec<RevisionId> {
    let set: BTreeSet<RevisionId> = candidates
        .into_iter()
        .map(|candidate| candidate.rev)
        .collect();
    set.into_iter().collect()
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
