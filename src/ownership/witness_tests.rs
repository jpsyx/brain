//! Which file is this boot's record: first use, normal use, and a lost one.

use std::os::unix::fs::symlink;

use super::schema::{Record, RecordError, ownership_dir, record_path, remove_all};
use super::witness::{Writer, witness_path};

const BOOT: &str = "00000000-0000-0000-0000-00000000b007";

fn is_lost<T>(result: &Result<T, RecordError>) -> bool {
    matches!(result, Err(RecordError::Lost))
}

/// Break a used record with `change`. Nobody may open it, and nothing may
/// appear in its place.
fn is_lost_after(change: impl FnOnce(&std::path::Path, &std::path::Path)) {
    let home = tempfile::tempdir().unwrap();
    let path = record_path(home.path(), BOOT);
    drop(Record::open(home.path(), BOOT).unwrap());
    change(&path, &witness_path(home.path(), BOOT));
    let before = std::fs::read(&path).ok();
    assert!(is_lost(&Record::open(home.path(), BOOT)));
    assert!(is_lost(&Record::open_read_only(home.path(), BOOT)));
    assert_eq!(std::fs::read(&path).ok(), before);
}

#[test]
fn a_used_record_is_never_replaced() {
    is_lost_after(|record, _| std::fs::remove_file(record).unwrap());
    is_lost_after(|record, _| std::fs::remove_dir_all(record.parent().unwrap()).unwrap());
    // A copy is another file, and what was written after it is missing in it.
    is_lost_after(|record, _| {
        let copy = record.with_extension("copy");
        std::fs::copy(record, &copy).unwrap();
        std::fs::rename(&copy, record).unwrap();
    });
    is_lost_after(|record, _| {
        std::fs::remove_file(record).unwrap();
        std::fs::write(record, b"").unwrap();
    });
    // Same file number, different or missing record ID inside meta.
    is_lost_after(|record, _| {
        rusqlite::Connection::open(record)
            .unwrap()
            .execute("UPDATE meta SET record_id = 'other'", [])
            .unwrap();
    });
    is_lost_after(|record, _| {
        rusqlite::Connection::open(record)
            .unwrap()
            .execute("DELETE FROM meta", [])
            .unwrap();
    });
}

#[test]
fn a_record_without_its_note_or_with_a_broken_one_is_lost() {
    is_lost_after(|_, note| std::fs::remove_file(note).unwrap());
    is_lost_after(|_, note| std::fs::write(note, b"{").unwrap());
    is_lost_after(|_, note| {
        std::fs::write(note, br#"{"schema_version":2,"record":null}"#).unwrap();
    });
    is_lost_after(|_, note| {
        std::fs::remove_file(note).unwrap();
        symlink(note.with_extension("missing"), note).unwrap();
    });
    is_lost_after(|_, note| {
        let target = note.with_extension("target");
        std::fs::copy(note, &target).unwrap();
        std::fs::remove_file(note).unwrap();
        symlink(&target, note).unwrap();
    });
}

#[test]
fn an_interrupted_first_use_starts_over() {
    let home = tempfile::tempdir().unwrap();
    // Brain died after the first note, then after half a record.
    Writer::lock(home.path())
        .unwrap()
        .write(BOOT, None)
        .unwrap();
    assert!(Record::open_read_only(home.path(), BOOT).unwrap().is_none());
    std::fs::create_dir_all(ownership_dir(home.path())).unwrap();
    std::fs::write(record_path(home.path(), BOOT), b"half").unwrap();
    assert!(Record::open_read_only(home.path(), BOOT).unwrap().is_none());
    drop(Record::open(home.path(), BOOT).unwrap());
    assert!(Record::open_read_only(home.path(), BOOT).unwrap().is_some());
}

#[test]
fn processes_that_start_together_agree_on_one_record() {
    let home = tempfile::tempdir().unwrap();
    let barrier = std::sync::Barrier::new(8);
    let identities = std::thread::scope(|scope| {
        let open = || {
            barrier.wait();
            Record::open(home.path(), BOOT).unwrap().file.identity
        };
        let threads = [(); 8].map(|()| scope.spawn(open));
        threads.map(|thread| thread.join().unwrap())
    });
    assert!(identities.iter().all(|identity| *identity == identities[0]));
}

#[test]
fn a_connection_from_before_the_loss_cannot_write() {
    let home = tempfile::tempdir().unwrap();
    let record = Record::open(home.path(), BOOT).unwrap();
    let mode: String = record
        .conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "delete", "a write-ahead log would allow the write");
    std::fs::remove_file(&record.file.path).unwrap();
    let written = record
        .conn
        .execute("INSERT INTO meta (record_id) VALUES ('other')", []);
    assert!(is_lost(&written.map_err(RecordError::from)));
}

#[test]
fn a_record_opened_before_the_loss_refuses_reads_after_deletion_or_replacement() {
    for replace_with_copy in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let record = Record::open(home.path(), BOOT).unwrap();
        assert!(record.file.require_current().is_ok());
        if replace_with_copy {
            let copy = record.file.path.with_extension("copy");
            std::fs::copy(&record.file.path, &copy).unwrap();
            std::fs::rename(&copy, &record.file.path).unwrap();
        } else {
            std::fs::remove_file(&record.file.path).unwrap();
        }
        assert!(is_lost(&record.file.require_current()));
        assert!(is_lost(&record.contents()));
        assert!(is_lost(&record.launch("missing")));
    }
}

#[test]
fn removing_everything_leaves_a_computer_that_never_had_a_record() {
    let home = tempfile::tempdir().unwrap();
    for _ in 0..2 {
        drop(Record::open(home.path(), BOOT).unwrap());
        remove_all(home.path(), BOOT).unwrap();
        assert!(!super::schema::is_present(home.path()));
        remove_all(home.path(), BOOT).unwrap();
    }
    // Interrupted after the record was deleted.
    drop(Record::open(home.path(), BOOT).unwrap());
    Writer::lock(home.path())
        .unwrap()
        .write(BOOT, None)
        .unwrap();
    std::fs::remove_dir_all(ownership_dir(home.path())).unwrap();
    drop(Record::open(home.path(), BOOT).unwrap());
}
