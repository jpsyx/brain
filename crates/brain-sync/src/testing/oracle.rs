//! The reference reducer the ledger's registers are checked against.

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Revision, RevisionId, Target};
use crate::register::Candidate;

/// Every target's candidates: the mutations on it that no mutation on the same
/// target in `revisions` has observed, sorted by revision id. Input order does
/// not matter.
#[must_use]
pub fn reduce(revisions: &[Revision]) -> BTreeMap<Target, Vec<Candidate>> {
    let observed: BTreeSet<(&Target, RevisionId)> = revisions
        .iter()
        .flat_map(|revision| &revision.mutations)
        .flat_map(|mutation| mutation.observed.iter().map(|id| (&mutation.target, *id)))
        .collect();

    let mut out: BTreeMap<Target, Vec<Candidate>> = BTreeMap::new();
    for revision in revisions {
        for mutation in &revision.mutations {
            if observed.contains(&(&mutation.target, revision.id)) {
                continue;
            }
            out.entry(mutation.target.clone())
                .or_default()
                .push(Candidate {
                    rev: revision.id,
                    replica: revision.replica,
                    at: mutation.at,
                    value: mutation.value.clone(),
                });
        }
    }
    for candidates in out.values_mut() {
        candidates.sort_by_key(|candidate| candidate.rev);
        // A revision delivered twice is one revision.
        candidates.dedup_by_key(|candidate| candidate.rev);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Value;
    use crate::testing::{edit, file, replica, revision};

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    fn revs(map: &BTreeMap<Target, Vec<Candidate>>, target: &Target) -> Vec<RevisionId> {
        map[target].iter().map(|candidate| candidate.rev).collect()
    }

    fn sorted(mut ids: Vec<RevisionId>) -> Vec<RevisionId> {
        ids.sort_unstable();
        ids
    }

    #[test]
    fn oracle_drops_observed_mutations() {
        let a = revision(replica(1), 10, vec![edit(file("a.md"), text("a"), &[], 10)]);
        let b = revision(
            replica(2),
            20,
            vec![edit(file("a.md"), text("b"), &[a.id], 20)],
        );
        let map = reduce(&[a, b.clone()]);
        assert_eq!(map.len(), 1);
        assert_eq!(
            map[&file("a.md")],
            vec![Candidate {
                rev: b.id,
                replica: replica(2),
                at: 20,
                value: text("b"),
            }]
        );
    }

    #[test]
    fn oracle_keeps_concurrent_mutations() {
        let a = revision(replica(1), 10, vec![edit(file("a.md"), text("a"), &[], 10)]);
        let b = revision(replica(2), 20, vec![edit(file("a.md"), text("b"), &[], 20)]);
        let map = reduce(&[a.clone(), b.clone()]);
        assert_eq!(revs(&map, &file("a.md")), sorted(vec![a.id, b.id]));
    }

    /// A fork on `a.md` that `merge` resolves, and on `b.md` a delete racing
    /// an edit. Observing one target never touches the other's candidates.
    fn five_revision_history() -> Vec<Revision> {
        let base = revision(
            replica(1),
            10,
            vec![
                edit(file("a.md"), text("a1"), &[], 10),
                edit(file("b.md"), text("b1"), &[], 10),
            ],
        );
        let left = revision(
            replica(2),
            20,
            vec![edit(file("a.md"), text("a2"), &[base.id], 20)],
        );
        let right = revision(
            replica(3),
            21,
            vec![
                edit(file("a.md"), text("a3"), &[base.id], 21),
                edit(file("b.md"), Value::Deleted, &[base.id], 21),
            ],
        );
        let rival = revision(
            replica(1),
            22,
            vec![edit(file("b.md"), text("b2"), &[base.id], 22)],
        );
        let merge = revision(
            replica(2),
            30,
            vec![edit(file("a.md"), text("merged"), &[left.id, right.id], 30)],
        );
        vec![base, left, right, rival, merge]
    }

    fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
        if items.len() <= 1 {
            return vec![items.to_vec()];
        }
        let mut out = Vec::new();
        for index in 0..items.len() {
            let mut rest = items.to_vec();
            let head = rest.remove(index);
            for mut tail in permutations(&rest) {
                tail.insert(0, head.clone());
                out.push(tail);
            }
        }
        out
    }

    #[test]
    fn oracle_ignores_input_order() {
        let history = five_revision_history();
        let expected = reduce(&history);
        assert_eq!(revs(&expected, &file("a.md")), vec![history[4].id]);
        assert_eq!(
            revs(&expected, &file("b.md")),
            sorted(vec![history[2].id, history[3].id])
        );

        let orders = permutations(&history);
        assert_eq!(orders.len(), 120);
        for order in orders {
            assert_eq!(reduce(&order), expected);
        }
    }
}
