use super::*;
use crate::ownership::test_support::{BOOT, ownership};

#[test]
fn immediate_access_restores_the_previous_timeout_on_success_error_and_unwind() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    mine.with_record(|record| {
        record.conn.busy_timeout(Duration::from_millis(37))?;
        Ok(())
    })
    .unwrap();
    for outcome in 0..3 {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            mine.try_with_record(|record| {
                let timeout: u64 = record
                    .conn
                    .query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
                assert_eq!(timeout, 0);
                match outcome {
                    0 => Ok(()),
                    1 => Err(RecordError::Unavailable("fixture failure".to_owned())),
                    _ => panic!("fixture unwind"),
                }
            })
        }));
        match outcome {
            0 => assert!(result.unwrap().is_ok()),
            1 => assert!(matches!(result.unwrap(), Err(RecordError::Unavailable(_)))),
            _ => assert!(result.is_err()),
        }
        let timeout: u64 = mine
            .with_record(|record| {
                Ok(record
                    .conn
                    .query_row("PRAGMA busy_timeout", [], |row| row.get(0))?)
            })
            .unwrap();
        assert_eq!(timeout, 37);
    }
}

#[test]
fn immediate_access_distinguishes_contention_from_damaged_storage_and_missing_identity() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    assert!(matches!(
        mine.try_with_record(|record| record.contents()),
        Err(RecordError::Busy)
    ));
    writer.execute_batch("ROLLBACK").unwrap();
    writer
        .execute_batch("ALTER TABLE claims RENAME TO saved_claims")
        .unwrap();
    let before = std::fs::read(&mine.record_file().path).unwrap();
    assert!(matches!(
        mine.try_with_record(|record| record.contents()),
        Err(RecordError::Damaged(_))
    ));
    assert_eq!(std::fs::read(&mine.record_file().path).unwrap(), before);
    writer
        .execute_batch("ALTER TABLE saved_claims RENAME TO claims")
        .unwrap();
    let mut lease = mine
        .claim(crate::ownership::test_support::identity(
            "old",
            "conversation",
            crate::ownership::model::SessionRole::Additional,
        ))
        .unwrap();
    lease.mark_spawning().unwrap();
    mine.with_record(|record| record.release(mine.tui_id(), "old"))
        .unwrap();
    let before = std::fs::read(&mine.record_file().path).unwrap();
    assert!(matches!(
        lease.try_mark_stopping(),
        Err(RecordError::Unavailable(_))
    ));
    assert_eq!(std::fs::read(&mine.record_file().path).unwrap(), before);
}

#[test]
fn immediate_access_requires_the_original_authority_before_and_after_the_operation() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let note = crate::ownership::witness::witness_path(home.path(), BOOT);
    let aside = home.path().join("saved-note");
    std::fs::rename(&note, &aside).unwrap();
    let called = std::cell::Cell::new(false);
    assert!(matches!(
        mine.try_with_record(|_| {
            called.set(true);
            Ok(())
        }),
        Err(RecordError::Lost)
    ));
    assert!(!called.get());
    std::fs::rename(&aside, &note).unwrap();
    assert!(matches!(
        mine.try_with_record(|_| {
            std::fs::rename(&note, &aside).unwrap();
            Ok(())
        }),
        Err(RecordError::Lost)
    ));
    std::fs::rename(&aside, &note).unwrap();
    assert!(mine.try_with_record(|record| record.contents()).is_ok());
}
