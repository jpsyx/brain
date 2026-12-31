//! Which file is this boot's record: first use, normal use, and a lost one.

use std::fs::Permissions;
use std::os::unix::fs::{PermissionsExt as _, symlink};

use super::schema::{Record, RecordError, ownership_dir, record_path, remove_all};
use super::witness::{
    READ_RETRY_LIMIT, Witness, Writer, read as read_witness, read_after_open, witness_dir,
    witness_path,
};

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
    is_lost_after(|record, _| {
        let directory = record.parent().unwrap();
        std::fs::remove_dir_all(directory).unwrap();
        std::fs::write(directory, b"not a directory").unwrap();
    });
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
    // Two IDs name no record, even if one or both are the right one.
    for second in ["SELECT record_id FROM meta", "VALUES ('other')"] {
        is_lost_after(|record, _| {
            rusqlite::Connection::open(record)
                .unwrap()
                .execute(&format!("INSERT INTO meta (record_id) {second}"), [])
                .unwrap();
        });
    }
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
    is_lost_after(|_, note| {
        std::fs::set_permissions(note, Permissions::from_mode(0o644)).unwrap();
    });
    is_lost_after(|_, note| {
        std::fs::hard_link(note, note.with_extension("hardlink")).unwrap();
    });
    is_lost_after(|_, note| {
        std::fs::set_permissions(note.parent().unwrap(), Permissions::from_mode(0o755)).unwrap();
    });
}

#[test]
fn unsafe_witness_directory_and_lock_are_damaged() {
    // A pre-existing world-readable lock file is refused as Damaged, not accepted or busy.
    let loose_lock_home = tempfile::tempdir().unwrap();
    let dir = witness_dir(loose_lock_home.path());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
    let lock = dir.join("lock");
    std::fs::write(&lock, b"").unwrap();
    std::fs::set_permissions(&lock, Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        Writer::lock(loose_lock_home.path()),
        Err(RecordError::Damaged(_))
    ));
    assert!(matches!(
        Record::open(loose_lock_home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));

    // A symlinked lock file (dangling or pointing at a real file) is Damaged, not Unavailable.
    for target_exists in [false, true] {
        let symlink_lock_home = tempfile::tempdir().unwrap();
        let dir = witness_dir(symlink_lock_home.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
        let target = dir.join("target");
        if target_exists {
            std::fs::write(&target, b"").unwrap();
            std::fs::set_permissions(&target, Permissions::from_mode(0o600)).unwrap();
        }
        symlink(&target, dir.join("lock")).unwrap();
        assert!(matches!(
            Writer::lock(symlink_lock_home.path()),
            Err(RecordError::Damaged(_))
        ));
        assert!(matches!(
            Record::open(symlink_lock_home.path(), BOOT),
            Err(RecordError::Damaged(_))
        ));
    }

    // A hardlinked or directory lock path is Damaged, not Unavailable.
    let hardlink_lock_home = tempfile::tempdir().unwrap();
    let dir = witness_dir(hardlink_lock_home.path());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
    let lock = dir.join("lock");
    std::fs::write(&lock, b"").unwrap();
    std::fs::set_permissions(&lock, Permissions::from_mode(0o600)).unwrap();
    std::fs::hard_link(&lock, dir.join("lock.link")).unwrap();
    assert!(matches!(
        Writer::lock(hardlink_lock_home.path()),
        Err(RecordError::Damaged(_))
    ));
    assert!(matches!(
        Record::open(hardlink_lock_home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));

    let dir_lock_home = tempfile::tempdir().unwrap();
    let dir = witness_dir(dir_lock_home.path());
    std::fs::create_dir_all(dir.join("lock")).unwrap();
    std::fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
    assert!(matches!(
        Writer::lock(dir_lock_home.path()),
        Err(RecordError::Damaged(_))
    ));
    assert!(matches!(
        Record::open(dir_lock_home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));

    // A pre-existing loose, regular-file, or symlinked witness directory is Damaged in Writer::lock.
    let loose_dir_home = tempfile::tempdir().unwrap();
    let dir = witness_dir(loose_dir_home.path());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        Writer::lock(loose_dir_home.path()),
        Err(RecordError::Damaged(_))
    ));

    let file_dir_home = tempfile::tempdir().unwrap();
    let dir = witness_dir(file_dir_home.path());
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    std::fs::write(&dir, b"not a directory").unwrap();
    assert!(matches!(
        Writer::lock(file_dir_home.path()),
        Err(RecordError::Damaged(_))
    ));

    for target_exists in [false, true] {
        let symlink_dir_home = tempfile::tempdir().unwrap();
        let dir = witness_dir(symlink_dir_home.path());
        std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
        let target = dir.with_extension("real");
        if target_exists {
            std::fs::create_dir_all(&target).unwrap();
            std::fs::set_permissions(&target, Permissions::from_mode(0o700)).unwrap();
        }
        symlink(&target, &dir).unwrap();
        assert!(matches!(
            Writer::lock(symlink_dir_home.path()),
            Err(RecordError::Damaged(_))
        ));
    }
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
        assert!(!super::schema::is_present(home.path()).unwrap());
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

#[test]
fn concurrent_reads_survive_atomic_witness_replacements() {
    let home = tempfile::tempdir().unwrap();
    let writer = Writer::lock(home.path()).unwrap();
    writer.write(BOOT, None).unwrap();

    let done = std::sync::atomic::AtomicBool::new(false);
    let barrier = std::sync::Barrier::new(5);
    std::thread::scope(|scope| {
        let readers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    let mut reads = 0usize;
                    while !done.load(std::sync::atomic::Ordering::Acquire) || reads < 10 {
                        let observed = read_witness(home.path(), BOOT).unwrap_or_else(|error| {
                            panic!(
                                "concurrent witness::read failed during atomic replace: {error:?}"
                            )
                        });
                        assert!(matches!(observed, Witness::Unfinished | Witness::Names(_)));
                        reads += 1;
                    }
                })
            })
            .collect();

        barrier.wait();
        for index in 0..400 {
            let value = (index % 2 == 1).then(|| format!("record-{index}:12345"));
            writer.write(BOOT, value.as_deref()).unwrap();
        }
        done.store(true, std::sync::atomic::Ordering::Release);

        for reader in readers {
            reader.join().unwrap();
        }
    });
}

#[test]
fn nlink_zero_retries_for_replace_and_delete_while_hardlink_and_retry_limit_fail_closed() {
    // 1. Atomic replace (Unfinished -> Names) right after open yields nlink == 0, then succeeds on retry.
    let replace_home = tempfile::tempdir().unwrap();
    let writer = Writer::lock(replace_home.path()).unwrap();
    writer.write(BOOT, None).unwrap();
    let mut attempts = 0usize;
    let observed = read_after_open(replace_home.path(), BOOT, || {
        attempts += 1;
        if attempts == 1 {
            writer.write(BOOT, Some("rec-1:99")).unwrap();
        }
    })
    .unwrap();
    assert_eq!(observed, Witness::Names("rec-1:99".to_owned()));
    assert_eq!(attempts, 2);

    // 2. Genuine deletion right after open yields nlink == 0, retries to Missing, and callers fail closed.
    let delete_home = tempfile::tempdir().unwrap();
    drop(Record::open(delete_home.path(), BOOT).unwrap());
    let mut attempts = 0usize;
    let observed = read_after_open(delete_home.path(), BOOT, || {
        attempts += 1;
        if attempts == 1 {
            std::fs::remove_file(witness_path(delete_home.path(), BOOT)).unwrap();
        }
    })
    .unwrap();
    assert_eq!(observed, Witness::Missing);
    assert_eq!(attempts, 1);
    assert!(is_lost(&Record::open(delete_home.path(), BOOT)));
    assert!(is_lost(&Record::open_read_only(delete_home.path(), BOOT)));

    // 3. Repeated replacements past the bounded retry limit fail closed as Lost.
    let exhausted_home = tempfile::tempdir().unwrap();
    let writer = Writer::lock(exhausted_home.path()).unwrap();
    writer.write(BOOT, None).unwrap();
    let mut attempts = 0usize;
    let observed = read_after_open(exhausted_home.path(), BOOT, || {
        attempts += 1;
        writer
            .write(BOOT, Some(&format!("rec-{attempts}:99")))
            .unwrap();
    });
    assert!(is_lost(&observed));
    assert_eq!(attempts, READ_RETRY_LIMIT);

    // 4. Hardlinked note (nlink > 1) fails closed immediately without retrying.
    let hardlink_home = tempfile::tempdir().unwrap();
    let writer = Writer::lock(hardlink_home.path()).unwrap();
    writer.write(BOOT, Some("rec-1:99")).unwrap();
    let note = witness_path(hardlink_home.path(), BOOT);
    std::fs::hard_link(&note, note.with_extension("hardlink")).unwrap();
    let mut attempts = 0usize;
    let observed = read_after_open(hardlink_home.path(), BOOT, || {
        attempts += 1;
    });
    assert!(is_lost(&observed));
    assert_eq!(attempts, 1);
}
