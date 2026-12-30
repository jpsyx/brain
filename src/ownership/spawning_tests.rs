//! Scheduling at publication must not lose never-started cleanup authority.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use super::model::SessionRole;
use super::schema::{Record, RecordError};
use super::test_support::{BOOT, identity, ownership};

type AfterOperation = Box<dyn FnOnce()>;

thread_local! {
    static AFTER_OPERATION: RefCell<Option<AfterOperation>> = const { RefCell::new(None) };
}

pub(super) fn after_record_operation() {
    let run = AFTER_OPERATION.with(|slot| slot.borrow_mut().take());
    if let Some(run) = run {
        run();
    }
}

pub(super) struct OperationBoundary;

impl OperationBoundary {
    pub(super) fn install(run: impl FnOnce() + 'static) -> Self {
        AFTER_OPERATION.with(|slot| {
            assert!(slot.borrow_mut().replace(Box::new(run)).is_none());
        });
        Self
    }
}

impl Drop for OperationBoundary {
    fn drop(&mut self) {
        AFTER_OPERATION.with(|slot| slot.borrow_mut().take());
    }
}

#[test]
fn exclusive_writer_after_spawning_publication_keeps_exact_cleanup_and_allows_retry() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let mut launch = identity("first", "conversation", SessionRole::Main);
    launch.instance_id = Some("tab".to_owned());
    let mut lease = mine.claim(launch).unwrap();
    mine.rename("tab", "renamed before publication").unwrap();
    mine.with_record(|record| {
        record.conn.busy_timeout(Duration::ZERO)?;
        Ok(())
    })
    .unwrap();
    let writer = Rc::new(RefCell::new(None));
    let published_writer = Rc::clone(&writer);
    let path = mine.record_file().path.clone();
    let _boundary = OperationBoundary::install(move || {
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.busy_timeout(Duration::ZERO).unwrap();
        let published: (String, i64, String) = conn
            .query_row(
                "SELECT state, revision, tab_title FROM launches WHERE launch_nonce = 'first'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            published,
            (
                "spawning".to_owned(),
                3,
                "renamed before publication".to_owned()
            )
        );
        conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
        *published_writer.borrow_mut() = Some(conn);
    });

    let marked = lease.mark_spawning();
    if marked.is_ok() {
        assert!(lease.recheck_before_spawn().is_err());
    }
    lease.cancel_before_spawn();
    drop(lease);
    drop(writer.borrow_mut().take().expect("post-publication writer"));
    mine.maintain(|_| None).unwrap();

    assert!(
        Record::open(home.path(), BOOT)
            .unwrap()
            .launch("first")
            .unwrap()
            .is_none(),
        "never-started published claim leaked after {marked:?}"
    );
    assert!(
        mine.claim(identity("retry", "conversation", SessionRole::Main))
            .is_ok()
    );
}

#[test]
fn post_publication_file_check_refuses_spawn_but_retains_original_cleanup() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let mut lease = mine
        .claim(identity("first", "conversation", SessionRole::Additional))
        .unwrap();
    let path = mine.record_file().path.clone();
    let removed = home.path().join("removed-record");
    let original = path.clone();
    let moved = removed.clone();
    let _boundary = OperationBoundary::install(move || {
        std::fs::rename(&original, moved).unwrap();
    });

    assert!(matches!(lease.mark_spawning(), Err(RecordError::Lost)));
    std::fs::rename(removed, path).unwrap();
    drop(lease);
    mine.maintain(|_| None).unwrap();

    assert!(
        Record::open(home.path(), BOOT)
            .unwrap()
            .launch("first")
            .unwrap()
            .is_none(),
        "the restored original record must retain exact never-started cleanup"
    );
    assert!(
        mine.claim(identity("retry", "conversation", SessionRole::Additional))
            .is_ok()
    );
}

#[test]
fn abandoned_publication_retries_when_the_missing_original_file_returns() {
    abandon_until_original_returns(false);
}

#[test]
fn abandoned_publication_preserves_a_replacement_until_the_original_file_returns() {
    abandon_until_original_returns(true);
}

#[test]
fn a_lost_witness_after_publication_refuses_spawn_and_preserves_cleanup() {
    use super::test_support::{WitnessLoss, original_witness, restore_witness};

    for loss in WitnessLoss::ALL {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let mut lease = mine
            .claim(identity("first", "conversation", SessionRole::Additional))
            .unwrap();
        let note = original_witness(home.path());
        let path = home.path().to_path_buf();
        let _boundary = OperationBoundary::install(move || loss.apply(&path));
        assert!(
            matches!(lease.mark_spawning(), Err(RecordError::Lost)),
            "{loss:?}"
        );
        drop(lease);
        assert!(matches!(mine.maintain(|_| None), Err(RecordError::Lost)));
        restore_witness(home.path(), &note);
        mine.maintain(|_| None).unwrap();
        assert!(
            Record::open(home.path(), BOOT)
                .unwrap()
                .launch("first")
                .unwrap()
                .is_none()
        );
        assert!(
            mine.claim(identity("retry", "conversation", SessionRole::Additional))
                .is_ok()
        );
    }
}

fn abandon_until_original_returns(replacement: bool) {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let mut lease = mine
        .claim(identity("first", "conversation", SessionRole::Additional))
        .unwrap();
    let path = mine.record_file().path.clone();
    let removed = home.path().join("removed-record");
    let original = path.clone();
    let moved = removed.clone();
    let _boundary = OperationBoundary::install(move || {
        std::fs::rename(original, moved).unwrap();
    });
    assert!(matches!(lease.mark_spawning(), Err(RecordError::Lost)));
    let replacement_bytes = replacement.then(|| {
        std::fs::copy(&removed, &path).unwrap();
        std::fs::read(&path).unwrap()
    });

    drop(lease);
    assert!(matches!(mine.maintain(|_| None), Err(RecordError::Lost)));
    if let Some(expected) = replacement_bytes {
        assert_eq!(std::fs::read(&path).unwrap(), expected);
        std::fs::remove_file(&path).unwrap();
    }
    std::fs::rename(removed, path).unwrap();
    mine.maintain(|_| None).unwrap();

    assert!(
        Record::open(home.path(), BOOT)
            .unwrap()
            .launch("first")
            .unwrap()
            .is_none(),
        "a refused cleanup must remain queued until the original file returns"
    );
    assert!(
        mine.claim(identity("retry", "conversation", SessionRole::Additional))
            .is_ok()
    );
}
