//! Opening, the stored identity and its rebinding.

use std::collections::BTreeSet;

use tempfile::TempDir;

use super::{HARDWARE, local, meta, open, snapshot, text, without, workspace};
use crate::ledger::{Ledger, OutboxRow};
use crate::model::WorkspaceId;
use crate::testing::{edit, file, replica, revision};

#[test]
fn open_creates_the_schema_and_a_stable_identity() {
    let dir = TempDir::new().unwrap();
    let ledger = open(&dir);
    assert!(dir.path().join("state/ledger.db").is_file());
    assert_eq!(ledger.workspace(), workspace());

    let pragma = |name: &str| -> String {
        ledger
            .conn
            .query_row(&format!("PRAGMA {name}"), [], |row| {
                row.get::<_, rusqlite::types::Value>(0)
            })
            .map(|value| format!("{value:?}"))
            .unwrap()
    };
    assert_eq!(pragma("journal_mode"), r#"Text("wal")"#);
    assert_eq!(pragma("synchronous"), "Integer(1)");
    assert_eq!(pragma("busy_timeout"), "Integer(5000)");

    let tables: BTreeSet<String> = snapshot(&ledger).into_keys().collect();
    let expected = [
        "applies",
        "attempts",
        "blobs",
        "candidates",
        "cursors",
        "dirty",
        "disk",
        "documents",
        "entries",
        "frontends",
        "join_paths",
        "join_rows",
        "leases",
        "legacy_objects",
        "meta",
        "mutations",
        "observed",
        "outbox",
        "own_segments",
        "pending",
        "requests",
        "revisions",
        "shown",
        "sqlite_sequence",
        "status",
        "transfers",
    ];
    assert_eq!(
        tables,
        expected.iter().map(|&name| name.to_owned()).collect()
    );
    assert_eq!(meta(&ledger, "schema_version").as_deref(), Some("12"));
    assert_eq!(meta(&ledger, "next_seq").as_deref(), Some("1"));
    assert_eq!(meta(&ledger, "next_ord").as_deref(), Some("1"));
    assert_eq!(meta(&ledger, "hardware").as_deref(), Some(HARDWARE));

    let (replica_id, stream, before) = (ledger.replica(), ledger.stream(), snapshot(&ledger));
    drop(ledger);
    let again = open(&dir);
    assert_eq!(again.replica(), replica_id);
    assert_eq!(again.stream(), stream);
    assert_eq!(snapshot(&again), before);
}

#[test]
fn a_different_hardware_id_mints_a_new_replica_and_stream() {
    let dir = TempDir::new().unwrap();
    let mut ledger = open(&dir);
    let (old_replica, old_stream) = (ledger.replica(), ledger.stream());
    let first = local(&ledger, &file("a.md"), text("one"), 10);
    let second = local(&ledger, &file("b.md"), text("two"), 20);
    assert!(ledger.record_local(&first).unwrap());
    assert!(ledger.record_local(&second).unwrap());
    let foreign = revision(replica(9), 30, vec![edit(file("c.md"), text("x"), &[], 30)]);
    assert!(ledger.insert_revision(&foreign).unwrap());
    ledger
        .conn
        .execute_batch(
            "UPDATE outbox SET seq = 1, segment = 'seg-1' WHERE ord = 1;
             INSERT INTO own_segments (first, last, name) VALUES (1, 1, 'seg-1');
             UPDATE meta SET value = '2' WHERE key = 'next_seq';",
        )
        .unwrap();
    let kept = without(snapshot(&ledger), &["meta", "outbox", "own_segments"]);
    drop(ledger);

    let moved = Ledger::open(&dir.path().join("state"), workspace(), "hardware-b").unwrap();
    assert_ne!(moved.replica(), old_replica);
    assert_ne!(moved.stream(), old_stream);
    assert_eq!(meta(&moved, "next_seq").as_deref(), Some("1"));
    assert_eq!(meta(&moved, "next_ord").as_deref(), Some("3"));
    assert_eq!(meta(&moved, "hardware").as_deref(), Some("hardware-b"));
    assert_eq!(
        moved.outbox().unwrap(),
        vec![
            OutboxRow {
                rev: first.id,
                ord: 1,
                seq: None,
                segment: None
            },
            OutboxRow {
                rev: second.id,
                ord: 2,
                seq: None,
                segment: None
            },
        ]
    );
    assert_eq!(snapshot(&moved)["own_segments"].len(), 0);
    assert_eq!(
        without(snapshot(&moved), &["meta", "outbox", "own_segments"]),
        kept
    );

    let (replica_id, stream) = (moved.replica(), moved.stream());
    drop(moved);
    let again = Ledger::open(&dir.path().join("state"), workspace(), "hardware-b").unwrap();
    assert_eq!((again.replica(), again.stream()), (replica_id, stream));
}

#[test]
fn a_different_workspace_is_refused() {
    let dir = TempDir::new().unwrap();
    let ledger = open(&dir);
    let replica_id = ledger.replica();
    drop(ledger);
    let other = WorkspaceId(uuid::Uuid::from_u128(
        0x4444_4444_4444_4444_8444_4444_4444_4444,
    ));
    let error = Ledger::open(&dir.path().join("state"), other, HARDWARE)
        .err()
        .expect("another workspace's ledger is refused")
        .to_string();
    assert!(error.contains(&workspace().to_string()), "{error}");
    assert!(error.contains(&other.to_string()), "{error}");
    assert_eq!(open(&dir).replica(), replica_id);
}

#[test]
fn a_ledger_from_a_newer_engine_is_refused() {
    let dir = TempDir::new().unwrap();
    let ledger = open(&dir);
    ledger
        .conn
        .execute(
            "UPDATE meta SET value = '99' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
    drop(ledger);
    let error = Ledger::open(&dir.path().join("state"), workspace(), HARDWARE)
        .err()
        .expect("a newer schema is refused")
        .to_string();
    assert!(error.contains("99"), "{error}");
}
