//! Placements spanning several segments, and completion by the head's last
//! sequence (plan unit M2.3).

use super::{fresh, local, text};
use crate::ledger::{OwnSegment, Placement};
use crate::model::RevisionId;
use crate::testing::file;

fn own(first: u64, last: u64, name: &str) -> OwnSegment {
    OwnSegment {
        first,
        last,
        name: name.to_owned(),
    }
}

#[test]
fn a_placement_spans_segments_and_a_head_completes_through_its_last_sequence() {
    let (_dir, mut ledger) = fresh();
    let mut revs: Vec<RevisionId> = Vec::new();
    for name in ["a.md", "b.md", "c.md"] {
        let revision = local(&ledger, &file(name), text(name), 10);
        assert!(ledger.record_local(&revision).unwrap());
        revs.push(revision.id);
    }
    ledger
        .place(&[
            Placement {
                segment: "s1".to_owned(),
                revisions: vec![(revs[0], 1), (revs[1], 2)],
            },
            Placement {
                segment: "s2".to_owned(),
                revisions: vec![(revs[2], 3)],
            },
        ])
        .unwrap();
    assert_eq!(ledger.next_seq().unwrap(), 4);
    assert_eq!(
        ledger.placed_segments().unwrap(),
        vec![own(1, 2, "s1"), own(3, 3, "s2")]
    );
    assert_eq!(
        ledger.placed_in("s1").unwrap(),
        vec![(1, revs[0]), (2, revs[1])]
    );

    assert!(!ledger.has_own_segment("s1").unwrap());
    ledger.add_own_segment(&own(1, 2, "s1")).unwrap();
    assert!(ledger.has_own_segment("s1").unwrap());

    assert_eq!(ledger.complete_through(2).unwrap().len(), 2);
    let left: Vec<RevisionId> = ledger.outbox().unwrap().iter().map(|row| row.rev).collect();
    assert_eq!(left, vec![revs[2]]);
    assert_eq!(ledger.placed_segments().unwrap(), vec![own(3, 3, "s2")]);
}

#[test]
fn a_placement_must_continue_from_the_next_sequence_without_a_gap() {
    let (_dir, mut ledger) = fresh();
    let revs: Vec<RevisionId> = ["a.md", "b.md"]
        .into_iter()
        .map(|name| {
            let revision = local(&ledger, &file(name), text(name), 10);
            ledger.record_local(&revision).unwrap();
            revision.id
        })
        .collect();
    let placement = |seqs: [u64; 2]| Placement {
        segment: "s1".to_owned(),
        revisions: vec![(revs[0], seqs[0]), (revs[1], seqs[1])],
    };
    for seqs in [[2, 3], [1, 3], [1, 1], [2, 1]] {
        assert!(ledger.place(&[placement(seqs)]).is_err(), "{seqs:?}");
        assert!(ledger.placed_segments().unwrap().is_empty());
        assert_eq!(ledger.next_seq().unwrap(), 1);
    }
    ledger.place(&[placement([1, 2])]).unwrap();
    assert_eq!(ledger.next_seq().unwrap(), 3);
}

#[test]
fn a_failed_placement_places_nothing() {
    let (_dir, mut ledger) = fresh();
    let revision = local(&ledger, &file("a.md"), text("a"), 10);
    ledger.record_local(&revision).unwrap();
    let unknown = local(&ledger, &file("b.md"), text("b"), 10).id;
    let placed = ledger.place(&[
        Placement {
            segment: "s1".to_owned(),
            revisions: vec![(revision.id, 1)],
        },
        Placement {
            segment: "s2".to_owned(),
            revisions: vec![(unknown, 2)],
        },
    ]);
    assert!(placed.is_err());
    assert!(ledger.placed_segments().unwrap().is_empty());
    assert_eq!(ledger.next_seq().unwrap(), 1);
}
