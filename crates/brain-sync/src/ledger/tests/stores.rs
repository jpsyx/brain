//! Stored revisions, entries, cursors and blobs read back as written.

use serde_json::json;

use super::{fresh, text};
use std::collections::BTreeMap;

use crate::ledger::{Blob, Cursor, Entry, PendingKind, PendingRow};
use crate::model::{Digest, RelPath, StreamId, revision_id};
use crate::testing::{edit, file, replica, revision};

#[test]
fn a_stored_revision_reads_back_with_its_unknown_keys() {
    let (_dir, mut ledger) = fresh();
    let mut mutation = edit(file("a.md"), text("a"), &[], 10);
    mutation.ext.insert("future".into(), json!({"k": [1, 2]}));
    let mut stored = revision(replica(1), 10, vec![mutation]);
    stored.ext.insert("note".into(), json!("kept"));
    stored.id = revision_id(&stored).unwrap();
    assert!(ledger.insert_revision(&stored).unwrap());
    assert_eq!(ledger.revision(stored.id).unwrap(), Some(stored));
}

#[test]
fn entries_cursors_and_blobs_round_trip() {
    let (_dir, mut ledger) = fresh();
    let digest = Digest([7; 32]);
    let entry = Entry {
        size: 6,
        mtime_ns: 1_763_499_990_000_000_123,
        inode: 42,
        sha256: digest,
    };
    let path = RelPath::new("notes/a.md").unwrap();
    assert_eq!(ledger.entry(&path).unwrap(), None);
    ledger.put_entry(&path, &entry).unwrap();
    assert_eq!(ledger.entry(&path).unwrap(), Some(entry));
    ledger.remove_entry(&path).unwrap();
    assert_eq!(ledger.entry(&path).unwrap(), None);

    let stream = StreamId(uuid::Uuid::from_u128(5));
    let cursor = Cursor {
        seq: 3,
        head_mtime_ms: Some(1_000),
        head_size: Some(77),
    };
    assert_eq!(ledger.cursor(stream).unwrap(), None);
    ledger.set_cursor(stream, &cursor).unwrap();
    assert_eq!(ledger.cursor(stream).unwrap(), Some(cursor));

    let blob = Blob {
        len: 6,
        staged: true,
        remote: false,
    };
    assert_eq!(ledger.blob(digest).unwrap(), None);
    ledger.put_blob(digest, &blob).unwrap();
    assert_eq!(ledger.blob(digest).unwrap(), Some(blob));
}

#[test]
fn pending_rows_keep_their_start_and_clear_by_kind() {
    let (_dir, mut ledger) = fresh();
    ledger
        .set_pending("a.md", PendingKind::Unreadable, "denied", 10)
        .unwrap();
    ledger
        .set_pending("a.md", PendingKind::Unreadable, "still denied", 20)
        .unwrap();
    ledger
        .set_pending(".", PendingKind::Unsupported, "bad pattern", 30)
        .unwrap();
    assert_eq!(
        ledger.pending().unwrap(),
        vec![
            PendingRow {
                path: ".".into(),
                kind: PendingKind::Unsupported,
                detail: "bad pattern".into(),
                since: 30,
            },
            PendingRow {
                path: "a.md".into(),
                kind: PendingKind::Unreadable,
                detail: "still denied".into(),
                since: 10,
            },
        ]
    );
    ledger
        .clear_pending("a.md", &[PendingKind::Changing])
        .unwrap();
    assert_eq!(ledger.pending().unwrap().len(), 2);
    ledger
        .clear_pending("a.md", &[PendingKind::Unreadable])
        .unwrap();
    assert_eq!(ledger.pending().unwrap().len(), 1);
}

#[test]
fn replacing_pending_rows_keeps_the_root_and_other_kinds() {
    let (_dir, mut ledger) = fresh();
    ledger
        .set_pending(".", PendingKind::Unsupported, "bad pattern", 1)
        .unwrap();
    ledger
        .set_pending("old.md", PendingKind::Unreadable, "denied", 1)
        .unwrap();
    ledger
        .set_pending("kept.md", PendingKind::Changing, "changed", 1)
        .unwrap();
    ledger
        .set_pending("gone", PendingKind::MissingObject, "absent", 1)
        .unwrap();
    let found = BTreeMap::from([
        (
            ("kept.md".to_owned(), PendingKind::Changing),
            "changed again".to_owned(),
        ),
        (
            ("new.md".to_owned(), PendingKind::Unsupported),
            "a symbolic link".to_owned(),
        ),
    ]);
    let kinds = [
        PendingKind::Unreadable,
        PendingKind::Changing,
        PendingKind::Unsupported,
    ];
    ledger.replace_pending(&kinds, &found, 5).unwrap();
    let rows: Vec<(String, PendingKind, i64)> = ledger
        .pending()
        .unwrap()
        .into_iter()
        .map(|row| (row.path, row.kind, row.since))
        .collect();
    assert_eq!(
        rows,
        vec![
            (".".into(), PendingKind::Unsupported, 1),
            ("gone".into(), PendingKind::MissingObject, 1),
            ("kept.md".into(), PendingKind::Changing, 1),
            ("new.md".into(), PendingKind::Unsupported, 5),
        ]
    );
}

/// The query plan of `sql`, one detail line per step.
fn plan(ledger: &crate::ledger::Ledger, sql: &str) -> String {
    let mut statement = ledger
        .conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    let details: Vec<String> = statement
        .query_map([], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    details.join("; ")
}

#[test]
fn lookups_by_digest_and_by_segment_name_use_an_index() {
    let (_dir, ledger) = fresh();
    let by_digest = plan(&ledger, "SELECT path FROM entries WHERE sha256 = x'00'");
    assert!(by_digest.contains("INDEX entries_sha256"), "{by_digest}");
    let by_name = plan(&ledger, "SELECT 1 FROM own_segments WHERE name = 'n'");
    assert!(by_name.contains("INDEX own_segments_name"), "{by_name}");
}
