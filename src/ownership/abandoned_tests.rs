//! Enqueue is independent of a cleanup worker waiting on the record.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::model::SessionRole;
use super::schema::Record;
use super::test_support::{BOOT, identity, ownership};

#[test]
fn abandoned_enqueue_does_not_wait_for_an_inflight_drain() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let first = mine
        .claim(identity("first", "one", SessionRole::Skill))
        .unwrap();
    let second = mine
        .claim(identity("second", "two", SessionRole::Skill))
        .unwrap();
    let record = Record::open(home.path(), BOOT).unwrap();
    let expected = record.launch("first").unwrap().unwrap().launch;
    mine.0.abandoned.lock().unwrap().push(expected);
    let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let (enqueued, next) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        let responsive = next.recv_timeout(Duration::from_secs(1)).is_ok();
        conn.execute_batch("ROLLBACK").unwrap();
        responsive
    });
    let drain = {
        let mine = mine.clone();
        std::thread::spawn(move || mine.retry_abandoned())
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !mine.record_locked_for_test() {
        assert!(Instant::now() < deadline, "drain never reached the writer");
        std::thread::yield_now();
    }

    drop(second);
    let _ = enqueued.send(());

    assert!(
        writer.join().unwrap(),
        "enqueue waited for the active cleanup"
    );
    drain.join().unwrap().unwrap();
    drop(first);
    assert!(mine.leave().unwrap().is_empty());
    assert!(record.contents().unwrap().owners.is_empty());
}

#[test]
fn ordered_leave_drains_abandoned_claims_alongside_maintenance() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let lease = mine
        .claim(identity("pending", "one", SessionRole::Skill))
        .unwrap();
    drop(lease);
    let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let drain = {
        let mine = mine.clone();
        std::thread::spawn(move || mine.retry_abandoned())
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !mine.record_locked_for_test() {
        assert!(Instant::now() < deadline, "drain never reached the writer");
        std::thread::yield_now();
    }
    let (done, result) = mpsc::channel();
    let leaving = std::thread::spawn(move || done.send(mine.leave()).unwrap());
    assert!(matches!(
        result.recv_timeout(Duration::from_millis(30)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    conn.execute_batch("ROLLBACK").unwrap();
    drain.join().unwrap().unwrap();
    assert!(
        result
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap()
            .is_empty()
    );
    leaving.join().unwrap();
    let contents = Record::open(home.path(), BOOT).unwrap().contents().unwrap();
    assert!(contents.owners.is_empty());
    assert!(contents.tuis.is_empty());
}
