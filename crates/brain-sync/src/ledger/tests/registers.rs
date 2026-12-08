//! Registers against the reference reducer, the shown set and the dirty set.

use std::collections::BTreeSet;

use super::{fresh, local, snapshot, text};
use crate::model::{Mutation, RelPath, Revision, RevisionId, Target, Value, seal};
use crate::testing::{Rng, edit, file, oracle, permutations, replica, revision};

#[test]
fn inserting_a_revision_twice_changes_nothing() {
    let (_dir, mut ledger) = fresh();
    let a = revision(replica(1), 10, vec![edit(file("a.md"), text("a"), &[], 10)]);
    let b = revision(
        replica(2),
        20,
        vec![edit(file("a.md"), text("b"), &[a.id], 20)],
    );
    assert!(ledger.insert_revision(&a).unwrap());
    assert!(ledger.insert_revision(&b).unwrap());
    let before = snapshot(&ledger);
    assert!(!ledger.insert_revision(&a).unwrap());
    assert!(!ledger.insert_revision(&b).unwrap());
    assert_eq!(snapshot(&ledger), before);
}

/// Each history is a list of revisions on `a.md` (and `b.md` where noted).
fn hand_built_histories() -> Vec<Vec<Revision>> {
    let a = file("a.md");
    let base = revision(replica(1), 10, vec![edit(a.clone(), text("1"), &[], 10)]);
    let next = revision(
        replica(2),
        20,
        vec![edit(a.clone(), text("2"), &[base.id], 20)],
    );
    let last = revision(
        replica(1),
        30,
        vec![edit(a.clone(), text("3"), &[next.id], 30)],
    );
    let chain = vec![base.clone(), next.clone(), last];

    let rival = revision(
        replica(3),
        21,
        vec![edit(a.clone(), text("r"), &[base.id], 21)],
    );
    let fork = vec![base.clone(), next.clone(), rival.clone()];

    let merge = revision(
        replica(2),
        40,
        vec![edit(a.clone(), text("m"), &[next.id, rival.id], 40)],
    );
    let fork_then_merge = vec![base, next, rival, merge];

    let b = file("b.md");
    let start = revision(
        replica(1),
        10,
        vec![
            edit(a.clone(), text("x"), &[], 10),
            edit(b.clone(), text("y"), &[], 10),
        ],
    );
    let delete = revision(
        replica(2),
        20,
        vec![
            edit(a.clone(), Value::Deleted, &[start.id], 20),
            edit(b.clone(), Value::Deleted, &[start.id], 20),
        ],
    );
    let edit_a = revision(replica(3), 25, vec![edit(a, text("x2"), &[start.id], 25)]);
    let edit_b = revision(replica(3), 15, vec![edit(b, text("y2"), &[start.id], 15)]);
    let delete_against_edit = vec![start, delete, edit_a, edit_b];

    vec![chain, fork, fork_then_merge, delete_against_edit]
}

fn assert_matches_oracle(history: &[Revision], delivery: &[Revision]) {
    let (_dir, mut ledger) = fresh();
    for revision in delivery {
        ledger.insert_revision(revision).unwrap();
    }
    let expected = oracle::reduce(history);
    assert_eq!(ledger.all_candidates().unwrap(), expected);
    for (target, candidates) in &expected {
        assert_eq!(&ledger.candidates(target).unwrap(), candidates);
    }
}

#[test]
fn registers_match_the_oracle_for_every_delivery_order() {
    for history in hand_built_histories() {
        for order in permutations(&history) {
            assert_matches_oracle(&history, &order);
        }
    }
}

fn index(rng: &mut Rng, bound: usize) -> usize {
    usize::try_from(rng.below(u64::try_from(bound).unwrap())).unwrap()
}

/// Up to 30 revisions over 5 targets from 3 replicas. Each mutation observes
/// a random subset of what its author had seen.
fn random_history(rng: &mut Rng) -> Vec<Revision> {
    let targets: Vec<Target> = (0..5).map(|n| file(&format!("t{n}.md"))).collect();
    let mut seen: [Vec<RevisionId>; 3] = Default::default();
    let mut all: Vec<Revision> = Vec::new();
    for step in 0..=index(rng, 30) {
        let author = index(rng, 3);
        for known in &all {
            if !seen[author].contains(&known.id) && rng.chance(1, 2) {
                seen[author].push(known.id);
            }
        }
        let at = i64::try_from(step).unwrap() * 10;
        let mut mutations: Vec<Mutation> = Vec::new();
        for (slot, target) in targets.iter().enumerate() {
            let last_chance = slot == 4 && mutations.is_empty();
            if !last_chance && !rng.chance(2, 5) {
                continue;
            }
            let observed: Vec<RevisionId> = seen[author]
                .iter()
                .copied()
                .filter(|_| rng.chance(1, 2))
                .collect();
            let value = match rng.below(4) {
                0 => Value::Deleted,
                n => text(&format!("v{n}")),
            };
            let skew = i64::try_from(rng.below(15)).unwrap();
            mutations.push(edit(target.clone(), value, &observed, at + skew));
        }
        let author_id = replica(u8::try_from(author + 1).unwrap());
        let made = revision(author_id, at, mutations);
        seen[author].push(made.id);
        all.push(made);
    }
    all
}

#[test]
fn registers_match_the_oracle_for_random_histories() {
    for seed in 1..=200 {
        let mut rng = Rng::new(seed);
        let history = random_history(&mut rng);
        let mut delivery = history.clone();
        for revision in &history {
            if rng.chance(1, 5) {
                delivery.push(revision.clone());
            }
        }
        rng.shuffle(&mut delivery);
        assert_matches_oracle(&history, &delivery);
    }
}

#[test]
fn a_mutation_arriving_after_its_observer_is_never_a_candidate() {
    let (_dir, mut ledger) = fresh();
    let a = revision(replica(1), 10, vec![edit(file("a.md"), text("a"), &[], 10)]);
    let b = revision(
        replica(2),
        20,
        vec![edit(file("a.md"), text("b"), &[a.id], 20)],
    );
    assert!(ledger.insert_revision(&b).unwrap());
    assert!(ledger.insert_revision(&a).unwrap());
    let revs: Vec<RevisionId> = ledger
        .candidates(&file("a.md"))
        .unwrap()
        .iter()
        .map(|candidate| candidate.rev)
        .collect();
    assert_eq!(revs, vec![b.id]);
}

#[test]
fn a_local_revision_observes_the_shown_set_and_replaces_it() {
    let (_dir, mut ledger) = fresh();
    let target = file("notes/a.md");
    let first = local(&ledger, &target, text("one"), 10);
    assert!(ledger.record_local(&first).unwrap());
    assert_eq!(ledger.shown(&target).unwrap(), BTreeSet::from([first.id]));
    assert_eq!(ledger.disk(&target).unwrap(), Some(text("one")));
    assert_eq!(ledger.outbox().unwrap().len(), 1);

    let second = local(&ledger, &target, text("two"), 20);
    assert_eq!(second.mutations[0].observed, BTreeSet::from([first.id]));
    assert!(ledger.record_local(&second).unwrap());
    assert_eq!(ledger.shown(&target).unwrap(), BTreeSet::from([second.id]));
    assert_eq!(ledger.disk(&target).unwrap(), Some(text("two")));
    let outbox = ledger.outbox().unwrap();
    assert_eq!(
        outbox
            .iter()
            .map(|row| (row.rev, row.ord))
            .collect::<Vec<_>>(),
        vec![(first.id, 1), (second.id, 2)]
    );
    let candidates = ledger.candidates(&target).unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].rev, second.id);
}

#[test]
fn a_local_revision_that_does_not_observe_the_shown_set_is_refused() {
    let (_dir, mut ledger) = fresh();
    let target = file("a.md");
    let first = local(&ledger, &target, text("one"), 10);
    assert!(ledger.record_local(&first).unwrap());
    let blind = seal(
        ledger.replica(),
        "member",
        20,
        vec![edit(target, text("two"), &[], 20)],
    )
    .unwrap();
    let before = snapshot(&ledger);
    assert!(ledger.record_local(&blind).is_err());
    assert_eq!(snapshot(&ledger), before);
}

#[test]
fn recording_another_replicas_revision_is_refused() {
    let (_dir, mut ledger) = fresh();
    let foreign = revision(replica(9), 10, vec![edit(file("a.md"), text("a"), &[], 10)]);
    assert!(ledger.record_local(&foreign).is_err());
    assert_eq!(ledger.outbox().unwrap().len(), 0);
    assert_eq!(ledger.revision(foreign.id).unwrap(), None);
}

#[test]
fn every_insert_marks_its_targets_dirty() {
    let (_dir, mut ledger) = fresh();
    let field = Target::Field {
        table: RelPath::new("tasks/tasks.csv").unwrap(),
        row: "r1".into(),
        field: "status".into(),
    };
    let a = revision(
        replica(1),
        10,
        vec![
            edit(file("a.md"), text("a"), &[], 10),
            edit(field.clone(), text("open"), &[], 10),
        ],
    );
    let b = revision(
        replica(2),
        20,
        vec![
            edit(file("a.md"), text("b"), &[a.id], 20),
            edit(file("b.md"), text("b"), &[], 20),
        ],
    );
    ledger.insert_revision(&a).unwrap();
    ledger.insert_revision(&b).unwrap();
    let dirty: BTreeSet<Target> = ledger.dirty().unwrap().into_iter().collect();
    assert_eq!(dirty, BTreeSet::from([file("a.md"), file("b.md"), field]));
    assert_eq!(ledger.dirty().unwrap().len(), 3);
}

#[test]
fn dirty_since_lists_the_targets_made_dirty_after_a_mark() {
    let (_dir, mut ledger) = fresh();
    let a = revision(replica(1), 10, vec![edit(file("a.md"), text("1"), &[], 10)]);
    ledger.insert_revision(&a).unwrap();
    let (first, m1) = ledger.dirty_since(-1).unwrap();
    assert_eq!(first, vec![file("a.md")]);

    let b = revision(replica(2), 20, vec![edit(file("b.md"), text("2"), &[], 20)]);
    ledger.insert_revision(&b).unwrap();
    let again = revision(
        replica(1),
        30,
        vec![edit(file("a.md"), text("3"), &[a.id], 30)],
    );
    ledger.insert_revision(&again).unwrap();
    let (changed, m2) = ledger.dirty_since(m1).unwrap();
    assert_eq!(changed, vec![file("b.md"), file("a.md")], "by mark");
    assert!(m2 > m1);
    assert_eq!(ledger.dirty_since(m2).unwrap(), (Vec::new(), m2));
}
