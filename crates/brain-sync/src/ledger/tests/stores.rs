//! Stored revisions, entries, cursors and blobs read back as written.

use serde_json::json;

use super::{fresh, text};
use crate::ledger::{Blob, Cursor, Entry};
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
