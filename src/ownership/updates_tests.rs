use std::time::{Duration, Instant};

use super::handle::Ownership;
use super::lease::LaunchLease;
use super::model::{LaunchState, SessionRole};
use super::schema::{Record, RecordError};
use super::test_support::{BOOT, identity, ownership};
use super::updates::Change;

fn fixture(home: &tempfile::TempDir, reserved: bool) -> (Ownership, LaunchLease) {
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let role = if reserved {
        SessionRole::Main
    } else {
        SessionRole::Additional
    };
    let mut launch = identity("original", "conversation", role);
    launch.instance_id = Some("same-tab".to_owned());
    let mut lease = mine.claim(launch).unwrap();
    lease.mark_spawning().unwrap();
    if reserved {
        lease.confirm_exit().unwrap();
    }
    (mine, lease)
}

fn defer(mine: &Ownership, reserved: bool) {
    if reserved {
        mine.defer_reserved_main_release("original");
    } else {
        mine.defer_title("original", "Ledger");
    }
}

#[test]
fn deferred_changes_never_retarget_a_newer_preparation_of_the_same_instance() {
    for reserved in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let (mine, mut old) = fixture(&home, reserved);
        defer(&mine, reserved);
        if !reserved {
            old.spawn_failed().unwrap();
        }
        let role = if reserved {
            SessionRole::Main
        } else {
            SessionRole::Additional
        };
        let mut launch = identity("newer", "conversation", role);
        launch.instance_id = Some("same-tab".to_owned());
        let _newer = mine.claim(launch).unwrap();
        let record = Record::open(home.path(), BOOT).unwrap();
        let before = record.launch("newer").unwrap().unwrap();

        mine.maintain(|_| None).unwrap();

        assert_eq!(record.launch("newer").unwrap().unwrap(), before);
        assert_eq!(before.launch.state, LaunchState::Claimed);
        assert!(record.launch("original").unwrap().is_none());
        assert!(!mine.has_deferred_updates());
    }
}

#[test]
fn revision_changes_and_cancellation_prevent_the_captured_write() {
    for reserved in [false, true] {
        for changed in [false, true] {
            let home = tempfile::tempdir().unwrap();
            let (mine, _lease) = fixture(&home, reserved);
            let mut record = Record::open(home.path(), BOOT).unwrap();
            let expected = record.launch("original").unwrap().unwrap().launch;
            if changed {
                record
                    .advance(mine.tui_id(), "original", expected.state)
                    .unwrap();
            }
            let before = std::fs::read(&mine.record_file().path).unwrap();
            let change = if reserved {
                Change::ReleaseReservation
            } else {
                Change::Title("Ledger".to_owned())
            };

            let completed = record
                .apply_current(&expected, &change, || changed)
                .unwrap();

            assert_eq!(completed, !changed);
            assert_eq!(std::fs::read(&mine.record_file().path).unwrap(), before);
        }
    }
}

#[test]
fn a_superseded_title_is_canceled_after_the_writer_wait() {
    let home = tempfile::tempdir().unwrap();
    let (mine, mut lease) = fixture(&home, false);
    let record = Record::open(home.path(), BOOT).unwrap();
    let original = record.launch("original").unwrap().unwrap().launch;
    mine.defer_title("original", "Superseded");
    let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let drain = {
        let mine = mine.clone();
        std::thread::spawn(move || mine.maintain(|_| None))
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !mine.record_locked_for_test() {
        assert!(Instant::now() < deadline, "drain did not reach writer");
        std::thread::yield_now();
    }

    mine.defer_title("original", "Ledger");
    writer.execute_batch("ROLLBACK").unwrap();
    drain.join().unwrap().unwrap();

    assert_eq!(record.launch("original").unwrap().unwrap().launch, original);
    assert!(mine.has_deferred_updates());
    mine.maintain(|_| None).unwrap();
    let renamed = record.launch("original").unwrap().unwrap().launch;
    assert_eq!(renamed.tab_title, "Ledger");
    assert_eq!(renamed.revision, original.revision + 1);
    assert!(!mine.has_deferred_updates());
    lease.spawn_failed().unwrap();
    assert!(mine.leave().unwrap().is_empty());
}

#[test]
fn deferred_changes_retain_their_exact_target_until_the_original_record_recovers() {
    for reserved in [false, true] {
        for missing in [false, true] {
            let home = tempfile::tempdir().unwrap();
            let (mine, mut lease) = fixture(&home, reserved);
            defer(&mine, reserved);
            let path = &mine.record_file().path;
            let aside = home.path().join("original-record");
            if missing {
                std::fs::rename(path, &aside).unwrap();
            } else {
                rusqlite::Connection::open(path)
                    .unwrap()
                    .execute_batch("ALTER TABLE claims RENAME TO saved_claims")
                    .unwrap();
            }
            let kept = if missing { &aside } else { path };
            let before = std::fs::read(kept).unwrap();

            assert!(matches!(
                mine.maintain(|_| None),
                Err(RecordError::Lost | RecordError::Damaged(_))
            ));
            assert_eq!(std::fs::read(kept).unwrap(), before);
            assert!(mine.has_deferred_updates());

            if missing {
                assert!(!path.exists());
                std::fs::rename(&aside, path).unwrap();
            } else {
                rusqlite::Connection::open(path)
                    .unwrap()
                    .execute_batch("ALTER TABLE saved_claims RENAME TO claims")
                    .unwrap();
            }
            mine.maintain(|_| None).unwrap();
            assert!(!mine.has_deferred_updates());
            let record = Record::open(home.path(), BOOT).unwrap();
            if reserved {
                assert!(record.launch("original").unwrap().is_none());
            } else {
                assert_eq!(
                    record.launch("original").unwrap().unwrap().launch.tab_title,
                    "Ledger"
                );
                lease.spawn_failed().unwrap();
            }
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}

#[test]
fn ordered_leave_drains_an_exact_queued_reservation_release() {
    let home = tempfile::tempdir().unwrap();
    let (mine, _lease) = fixture(&home, true);
    mine.defer_reserved_main_release("original");

    assert!(mine.leave().unwrap().is_empty());

    let contents = Record::open(home.path(), BOOT).unwrap().contents().unwrap();
    assert!(contents.owners.is_empty());
    assert!(contents.tuis.is_empty());
    assert!(!mine.has_deferred_updates());
}
