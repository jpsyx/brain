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
        assert_eq!(ledger.placed_segments().unwrap().len(), 0);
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
    assert_eq!(ledger.placed_segments().unwrap().len(), 0);
    assert_eq!(ledger.next_seq().unwrap(), 1);
}

fn pragma(ledger: &crate::ledger::Ledger, name: &str) -> i64 {
    ledger
        .conn
        .pragma_query_value(None, name, |row| row.get(0))
        .unwrap()
}

#[test]
fn a_durable_commit_runs_with_full_sync_and_full_fsync_then_restores_normal() {
    let (_dir, mut ledger) = fresh();
    ledger.full_fsync = true;
    let seen = ledger
        .durably(|tx| {
            let level: i64 = tx.pragma_query_value(None, "synchronous", |row| row.get(0))?;
            let full: i64 = tx.pragma_query_value(None, "fullfsync", |row| row.get(0))?;
            Ok((level, full))
        })
        .unwrap();
    assert_eq!(seen, (2, 1), "FULL, with F_FULLFSYNC");
    assert_eq!(pragma(&ledger, "synchronous"), 1, "back to NORMAL");
    assert_eq!(pragma(&ledger, "fullfsync"), 0);
    assert_eq!(ledger.durable_commits(), 1);
}

#[test]
fn under_the_test_switch_a_durable_commit_stays_full_but_skips_full_fsync() {
    let (_dir, mut ledger) = fresh();
    ledger.full_fsync = false;
    let seen = ledger
        .durably(|tx| {
            let level: i64 = tx.pragma_query_value(None, "synchronous", |row| row.get(0))?;
            let full: i64 = tx.pragma_query_value(None, "fullfsync", |row| row.get(0))?;
            Ok((level, full))
        })
        .unwrap();
    assert_eq!(seen, (2, 0), "FULL, with a plain fsync");
}

/// A placement names a segment that is uploaded right after, and an apply
/// row precedes a swap on disk: neither commit may be lost to a power cut
/// once its effect may have happened (final review I3).
#[test]
fn placing_and_journaling_an_install_commit_durably() {
    let (dir, mut ledger) = fresh();
    let revision = local(&ledger, &file("a.md"), text("a"), 10);
    assert!(ledger.record_local(&revision).unwrap());

    ledger
        .place(&[Placement {
            segment: "s1".to_owned(),
            revisions: vec![(revision.id, 1)],
        }])
        .unwrap();
    assert_eq!(ledger.durable_commits(), 1, "the placement");

    ledger
        .begin_apply(&crate::ledger::Apply {
            path: crate::model::RelPath::new("a.md").unwrap(),
            rev: revision.id,
            install: dir.path().join("staging/install/a"),
            inode: 7,
            state: crate::ledger::ApplyState::Prepared,
            started: 10,
            prior: None,
        })
        .unwrap();
    assert_eq!(ledger.durable_commits(), 2, "the apply row");
    assert_eq!(pragma(&ledger, "synchronous"), 1);
}

#[test]
fn a_group_of_apply_rows_is_one_durable_commit_with_a_result_each() {
    let (dir, mut ledger) = fresh();
    let revision = local(&ledger, &file("a.md"), text("a"), 10);
    assert!(ledger.record_local(&revision).unwrap());
    let row = |path: &str, name: &str| crate::ledger::Apply {
        path: crate::model::RelPath::new(path).unwrap(),
        rev: revision.id,
        install: dir.path().join("staging/install").join(name),
        inode: 7,
        state: crate::ledger::ApplyState::Prepared,
        started: 10,
        prior: None,
    };
    let (first, again, other) = (row("a.md", "1"), row("a.md", "2"), row("b.md", "3"));

    let results = ledger.begin_applies(&[&first, &again, &other]).unwrap();

    assert_eq!(ledger.durable_commits(), 1);
    let ok: Vec<bool> = results.iter().map(Result::is_ok).collect();
    assert_eq!(ok, [true, false, true], "the second row of a.md is refused");
    assert_eq!(ledger.applies().unwrap().len(), 2);
}
