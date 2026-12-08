use super::*;
use std::{cell::Cell, os::unix::fs::PermissionsExt as _, time::Duration};

#[test]
fn changed_capture_is_bounded_and_never_queried() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("state.db");
    fs::write(&path, "initial").unwrap();
    let attempts = Cell::new(0);
    let mut delays = Vec::new();
    let error = read_with(
        &path,
        |_| -> Result<()> { panic!("unstable image reached SQLite") },
        || {
            attempts.set(attempts.get() + 1);
            fs::write(&path, attempts.get().to_string()).unwrap();
        },
        |delay| delays.push(delay),
    )
    .expect_err("a capture that keeps changing fails");
    assert_eq!(attempts.get(), ATTEMPTS);
    assert_eq!(delays.len(), ATTEMPTS - 1);
    assert!(delays.iter().all(|delay| *delay > Duration::ZERO));
    assert!(
        error.downcast_ref::<SnapshotChanged>().is_some(),
        "the failure is typed, so callers can treat it as contention: {error:#}"
    );
}

#[test]
fn copied_database_is_private_and_removed_after_query() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("state.db");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch("CREATE TABLE evidence(value TEXT); INSERT INTO evidence VALUES('fixture');")
        .unwrap();
    drop(connection);
    let private = read(&path, |connection| {
        let private = PathBuf::from(connection.path().unwrap());
        assert_eq!(fs::metadata(&private)?.permissions().mode() & 0o777, 0o600);
        assert_eq!(
            fs::metadata(private.parent().unwrap())?
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        let value: String =
            connection.query_row("SELECT value FROM evidence", [], |row| row.get(0))?;
        assert_eq!(value, "fixture");
        Ok(private)
    })
    .unwrap()
    .unwrap();
    assert!(!private.parent().unwrap().exists());
}

#[test]
fn a_component_that_grows_while_it_is_copied_is_a_change_not_damage() {
    let error = complete(5, 4).expect_err("a short read means the file changed");
    assert!(
        error.downcast_ref::<SnapshotChanged>().is_some(),
        "{error:#}"
    );
    assert!(complete(4, 4).is_ok());
}

#[test]
fn reads_active_wal_database_with_uncheckpointed_frames() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("state.db");
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA wal_autocheckpoint=0;
             CREATE TABLE evidence(value TEXT);
             INSERT INTO evidence VALUES('from-wal');",
        )
        .unwrap();
    let wal_path = PathBuf::from(format!("{}-wal", path.display()));
    assert!(
        fs::metadata(&wal_path).is_ok_and(|metadata| metadata.len() > 0),
        "test fixture requires non-empty WAL frames"
    );

    let value = read(&path, |connection| {
        let value: String =
            connection.query_row("SELECT value FROM evidence", [], |row| row.get(0))?;
        Ok(value)
    })
    .expect("reading active WAL snapshot must succeed")
    .expect("snapshot row");
    assert_eq!(value, "from-wal");
    drop(writer);
}

#[test]
fn transient_mutation_recovers_after_three_busy_attempts() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("state.db");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch("CREATE TABLE evidence(value TEXT); INSERT INTO evidence VALUES('fixture');")
        .unwrap();
    drop(connection);
    let attempts = Cell::new(0);
    let mut delays = Vec::new();
    let value = read_with(
        &path,
        |connection| {
            let value: String =
                connection.query_row("SELECT value FROM evidence", [], |row| row.get(0))?;
            Ok(value)
        },
        || {
            let attempt = attempts.get() + 1;
            attempts.set(attempt);
            if attempt <= 3 {
                fs::write(format!("{}-wal", path.display()), format!("mut-{attempt}")).unwrap();
            } else if attempt == 4 {
                let _ = fs::remove_file(format!("{}-wal", path.display()));
            }
        },
        |delay| delays.push(delay),
    )
    .expect("transient burst should recover within bounded retry budget")
    .expect("snapshot row");
    assert_eq!(value, "fixture");
    assert_eq!(attempts.get(), 5);
    assert_eq!(delays.len(), 4);
    assert!(delays.iter().all(|delay| *delay > Duration::ZERO));
}
