//! What documents need from the ledger (plan unit M3.2): their cells on
//! disk, their candidates and history, the guarded write's commit and its
//! journal.

use std::collections::BTreeSet;

use super::{fresh, local, text};
use crate::ledger::{DocumentWrite, Entry, Prior};
use crate::model::{Digest, RelPath, Target, Value};
use crate::table::Cells;
use crate::testing::{edit, file, replica, revision};

fn doc() -> RelPath {
    RelPath::new("data/table.txt").unwrap()
}

fn row(name: &str) -> Target {
    Target::Row {
        table: doc(),
        row: name.to_owned(),
    }
}

fn field(row: &str, name: &str) -> Target {
    Target::Field {
        table: doc(),
        row: row.to_owned(),
        field: name.to_owned(),
    }
}

fn entry(n: u8) -> Entry {
    Entry {
        size: u64::from(n),
        mtime_ns: i64::from(n),
        inode: u64::from(n),
        sha256: Digest([n; 32]),
    }
}

#[test]
fn a_document_reads_back_its_cells_candidates_and_texts() {
    let (_dir, mut ledger) = fresh();
    let created = revision(
        ledger.replica(),
        10,
        vec![
            edit(row("r1"), Value::Present, &[], 10),
            edit(field("r1", "name"), text("a"), &[], 10),
        ],
    );
    assert!(ledger.record_local(&created).unwrap());
    let other = revision(
        replica(9),
        20,
        vec![edit(field("r1", "name"), text("b"), &[], 20)],
    );
    ledger.insert_revision(&other).unwrap();
    ledger
        .record_local(&revision(
            ledger.replica(),
            30,
            vec![edit(file("plain.md"), text("f"), &[], 30)],
        ))
        .unwrap();

    let disk: Cells = [
        (row("r1"), Value::Present),
        (field("r1", "name"), text("a")),
    ]
    .into_iter()
    .collect();
    assert_eq!(ledger.doc_disk(&doc()).unwrap(), disk);
    assert_eq!(ledger.disk_docs().unwrap(), [doc()]);
    let candidates = ledger.doc_candidates(&doc()).unwrap();
    assert_eq!(candidates[&field("r1", "name")].len(), 2);
    assert!(!candidates.contains_key(&file("plain.md")));
    let texts = ledger.doc_texts(&doc()).unwrap();
    assert_eq!(
        texts["name"],
        ["a", "b"]
            .map(str::to_owned)
            .into_iter()
            .collect::<BTreeSet<_>>()
    );
    // One file and one present row are live.
    assert_eq!(ledger.live_entities().unwrap(), 2);
}

#[test]
fn finishing_a_write_sets_disk_shown_entry_and_clears_the_document() {
    let (_dir, mut ledger) = fresh();
    let mine = local(&ledger, &field("r1", "name"), text("mine"), 10);
    ledger.record_local(&mine).unwrap();
    let theirs = revision(
        replica(9),
        20,
        vec![
            edit(row("r1"), Value::Present, &[], 20),
            edit(field("r1", "name"), text("theirs"), &[], 20),
        ],
    );
    ledger.insert_revision(&theirs).unwrap();
    let write = DocumentWrite {
        path: doc(),
        desired: [
            (row("r1"), Value::Present),
            (field("r1", "name"), text("theirs")),
        ]
        .into_iter()
        .collect(),
        prior: Some(Prior {
            size: 1,
            mtime_ns: 2,
            inode: 3,
        }),
        written: None,
        after: None,
        started: 5,
    };
    ledger.begin_document(&write).unwrap();
    assert_eq!(
        ledger.document_writes().unwrap(),
        std::slice::from_ref(&write)
    );
    let after = Prior {
        size: 9,
        mtime_ns: 8,
        inode: 7,
    };
    ledger
        .wrote_document(&doc(), &write.desired, Some(after))
        .unwrap();
    let journaled = ledger.document_writes().unwrap();
    assert_eq!(journaled[0].written.as_ref(), Some(&write.desired));
    assert_eq!(journaled[0].after, Some(after));

    // The adapter's rule rewrote the name: a local edit on top of both.
    let rule = revision(
        ledger.replica(),
        30,
        vec![edit(
            field("r1", "name"),
            text("THEIRS"),
            &[mine.id, theirs.id],
            30,
        )],
    );
    let written: Cells = [
        (row("r1"), Value::Present),
        (field("r1", "name"), text("THEIRS")),
    ]
    .into_iter()
    .collect();
    ledger
        .finish_document(
            &doc(),
            &written,
            std::slice::from_ref(&rule),
            Some(&entry(7)),
        )
        .unwrap();

    assert_eq!(ledger.doc_disk(&doc()).unwrap(), written);
    assert_eq!(
        ledger.shown(&row("r1")).unwrap(),
        std::iter::once(theirs.id).collect()
    );
    assert_eq!(
        ledger.shown(&field("r1", "name")).unwrap(),
        std::iter::once(rule.id).collect()
    );
    assert_eq!(ledger.entry(&doc()).unwrap(), Some(entry(7)));
    assert_eq!(ledger.dirty().unwrap().len(), 0);
    assert_eq!(ledger.document_writes().unwrap().len(), 0);
    assert_eq!(
        ledger.outbox().unwrap().len(),
        2,
        "mine and the rule's edit"
    );
}

#[test]
fn settling_a_document_shows_what_disk_holds_and_clears_it() {
    let (_dir, mut ledger) = fresh();
    let mine = local(&ledger, &field("r1", "name"), text("same"), 10);
    ledger.record_local(&mine).unwrap();
    let same = revision(
        replica(9),
        20,
        vec![edit(field("r1", "name"), text("same"), &[], 20)],
    );
    ledger.insert_revision(&same).unwrap();
    ledger.settle_document(&doc()).unwrap();
    assert_eq!(
        ledger.shown(&field("r1", "name")).unwrap(),
        [mine.id, same.id].into_iter().collect()
    );
    assert_eq!(ledger.dirty().unwrap().len(), 0);
}

#[test]
fn adopting_a_cell_shows_every_candidate_with_its_value() {
    let (_dir, mut ledger) = fresh();
    let theirs = revision(
        replica(9),
        20,
        vec![edit(field("r1", "name"), text("x"), &[], 20)],
    );
    ledger.insert_revision(&theirs).unwrap();
    ledger.adopt(&field("r1", "name"), &text("x")).unwrap();
    assert_eq!(ledger.disk(&field("r1", "name")).unwrap(), Some(text("x")));
    assert_eq!(
        ledger.shown(&field("r1", "name")).unwrap(),
        std::iter::once(theirs.id).collect()
    );
    assert!(
        ledger
            .observed_on(&row("r1"), theirs.id)
            .is_ok_and(|seen| !seen)
    );
}

#[test]
fn finishing_a_write_shows_nothing_new_for_a_cell_it_did_not_write() {
    let (_dir, mut ledger) = fresh();
    let created = revision(
        ledger.replica(),
        10,
        vec![
            edit(row("r1"), Value::Present, &[], 10),
            edit(field("r1", "name"), text("a"), &[], 10),
        ],
    );
    ledger.record_local(&created).unwrap();
    // Another replica deletes the row and, unseen, edits the field.
    let deleted = revision(
        replica(9),
        30,
        vec![edit(row("r1"), Value::Deleted, &[created.id], 30)],
    );
    let edited = revision(
        replica(8),
        20,
        vec![edit(field("r1", "name"), text("b"), &[created.id], 20)],
    );
    ledger.insert_revision(&deleted).unwrap();
    ledger.insert_revision(&edited).unwrap();
    // The hidden row is removed from the file: nothing of it is written.
    ledger
        .finish_document(&doc(), &Cells::new(), &[], None)
        .unwrap();
    assert_eq!(
        ledger.shown(&row("r1")).unwrap(),
        std::iter::once(deleted.id).collect()
    );
    assert!(
        ledger.shown(&field("r1", "name")).unwrap().is_empty(),
        "the field's edit was never on disk"
    );
}
