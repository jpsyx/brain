//! Genesis bookkeeping (plan unit M6.2, schema step 11).

use super::{fresh, meta};
use crate::ledger::{Blob, GenesisPhase, LegacyObject, Route};
use crate::model::Digest;
use crate::remote::RemoteEntry;

fn has_column(ledger: &super::Ledger, table: &str, column: &str) -> bool {
    ledger
        .conn
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
            [table, column],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_blob_keeps_its_sha1_when_its_row_is_written_again() {
    let (_dir, mut ledger) = fresh();
    let digest = Digest([7; 32]);
    let blob = Blob {
        len: 6,
        staged: true,
        remote: false,
    };
    ledger.put_blob(digest, &blob).unwrap();
    ledger.set_blob_sha1(digest, &[9; 20]).unwrap();
    ledger
        .put_blob(
            digest,
            &Blob {
                remote: true,
                ..blob
            },
        )
        .unwrap();
    assert_eq!(ledger.blob_sha1(digest).unwrap(), Some([9; 20]));
    assert!(ledger.blob(digest).unwrap().is_some_and(|blob| blob.remote));
}

#[test]
fn the_listing_and_the_tallies_are_kept_and_done_drops_the_listing() {
    let (_dir, mut ledger) = fresh();
    assert_eq!(ledger.genesis_phase().unwrap(), None);
    ledger
        .set_genesis_phase(GenesisPhase::Running, 100)
        .unwrap();
    let entry = |key: &str, sha1: Option<&str>| RemoteEntry {
        key: key.to_owned(),
        size: 3,
        mod_time_ms: 50,
        sha1: sha1.map(str::to_owned),
    };
    ledger
        .store_legacy_listing(&[entry("a.md", Some("ABCD")), entry("b.md", None)])
        .unwrap();
    assert_eq!(ledger.legacy_listed().unwrap(), Some(2));
    assert_eq!(
        ledger.legacy_object("a.md").unwrap(),
        Some(LegacyObject {
            size: 3,
            sha1: Some("abcd".to_owned()),
            mod_time_ms: 50
        })
    );
    ledger
        .add_genesis_tally(Route::CopiedByHash, 2, 30)
        .unwrap();
    ledger.add_genesis_tally(Route::CopiedByHash, 1, 5).unwrap();
    assert_eq!(ledger.genesis_tally(Route::CopiedByHash).unwrap(), (3, 35));
    assert_eq!(ledger.genesis_tally(Route::Uploaded).unwrap(), (0, 0));

    ledger
        .set_genesis_phase(GenesisPhase::Captured, 150)
        .unwrap();
    ledger.set_genesis_phase(GenesisPhase::Done, 200).unwrap();

    assert_eq!(ledger.genesis_phase().unwrap(), Some(GenesisPhase::Done));
    assert_eq!(ledger.genesis_times().unwrap(), (Some(100), Some(200)));
    assert!(!has_column(&ledger, "blobs", "sha1"));
    assert!(!has_column(&ledger, "legacy_objects", "path"));
    assert_eq!(meta(&ledger, "genesis_listed").as_deref(), Some("2"));
    assert_eq!(ledger.genesis_tally(Route::CopiedByHash).unwrap(), (3, 35));
    let digest = Digest([1; 32]);
    let blob = Blob {
        len: 1,
        staged: false,
        remote: true,
    };
    ledger.put_blob(digest, &blob).unwrap();
    assert_eq!(ledger.blob(digest).unwrap(), Some(blob), "blobs still work");
}

#[test]
fn a_listing_can_be_forgotten_without_binding_the_ledger() {
    let (dir, mut ledger) = fresh();
    ledger
        .set_genesis_phase(GenesisPhase::Running, 100)
        .unwrap();
    let entry = RemoteEntry {
        key: "a.md".to_owned(),
        size: 3,
        mod_time_ms: 50,
        sha1: None,
    };
    ledger.store_legacy_listing(&[entry]).unwrap();
    let state = dir.path().join("state");

    super::super::Ledger::forget_legacy_listing(&state).unwrap();

    assert_eq!(ledger.legacy_listed().unwrap(), None);
    assert_eq!(ledger.legacy_object("a.md").unwrap(), None);
    assert_eq!(ledger.genesis_phase().unwrap(), Some(GenesisPhase::Running));
    let missing = tempfile::tempdir().unwrap();
    super::super::Ledger::forget_legacy_listing(missing.path()).unwrap();
    assert!(
        !missing.path().join("ledger.db").exists(),
        "nothing created"
    );
}
